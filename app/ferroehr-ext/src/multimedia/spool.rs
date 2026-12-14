// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The large base64 `DV_MULTIMEDIA.data` of a canonical JSON request body,
//! decoded as the body streams in (#5955).
//!
//! A commit of a 32 MiB blob carries 43 MiB of base64 text. Read whole and then
//! decoded, the body and its decoded text sit in memory together. A
//! [`BodySpool`] reads the body frame by frame instead: it copies the JSON to a
//! small rewritten body, and each string a `data` member holds that decodes
//! past the offload threshold goes to a spool as its decoded bytes, with a
//! placeholder in its place. The commit's plan takes the spooled bytes by the
//! placeholder and uploads them, so the bytes of a blob are held once,
//! decoded, and no text of them at all. They stay spooled until the request
//! ends, so a request that runs again finds them again.
//!
//! A string the spool cannot reproduce exactly, one with an escape, a character
//! outside standard base64 or padding before its end, is given back as the text
//! it was: the bytes decoded so far are encoded again, which for whole unpadded
//! groups of standard base64 is the text they came from, and the rest is copied
//! as it came. The decode and the refusals that follow are then the ones the
//! whole body would have met.
//!
//! The placeholder names a random token, which the request never sees. A body
//! that sends a placeholder of its own names no spooled blob, and its `data` is
//! refused as the text it is: no base64. No openEHR spec governs how a request
//! body is read: our own design.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;
use bytes::Bytes;
use sha2::{Digest as _, Sha256};

use super::offload::b64;

/// The text a spooled `data` holds in the rewritten body, before its token.
pub(super) const PLACEHOLDER: &str = "ferroehr-spooled-blob:";

/// The base64 characters decoded at once: a whole number of 4-character
/// groups.
const WINDOW: usize = 64 * 1024;

/// The room a rewritten body starts with: its JSON without the spooled text.
pub(super) const REWRITTEN_CAPACITY: usize = 64 * 1024;

/// The decoded bytes one spooled chunk holds.
const CHUNK: usize = 1024 * 1024;

/// The blobs spooled from the bodies in flight, by token.
#[derive(Debug, Default, Clone)]
pub(super) struct Spools(Arc<Mutex<BTreeMap<String, Spooled>>>);

/// One spooled blob: its SHA-256, its decoded length, and its bytes.
pub(super) struct Spooled {
    pub(super) digest: [u8; 32],
    pub(super) size: u64,
    pub(super) chunks: Vec<Bytes>,
}

// NOTE: our own design, a spooled blob's bytes are clinical content, so its `Debug` names only
// its length.
impl std::fmt::Debug for Spooled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spooled")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl Spools {
    /// The token of `text` when it is a placeholder.
    fn token(text: &str) -> Option<&str> {
        text.strip_prefix(PLACEHOLDER)
    }

    /// The decoded length of the blob `text` names, when it names a spooled
    /// one.
    pub(super) fn size_of(&self, text: &str) -> Option<u64> {
        let token = Self::token(text)?;
        self.lock().get(token).map(|spooled| spooled.size)
    }

    /// The blob `text` names, when it names one. It stays spooled until its
    /// request ends, so a request that runs again finds it again.
    pub(super) fn spooled(&self, text: &str) -> Option<Spooled> {
        let token = Self::token(text)?;
        self.lock().get(token).map(|held| Spooled {
            digest: held.digest,
            size: held.size,
            chunks: held.chunks.clone(),
        })
    }

    /// The base64 text of the blob `text` names: the text the body carried.
    pub(super) fn text_of(&self, text: &str) -> Option<String> {
        let token = Self::token(text)?;
        let held = self.lock();
        let spooled = held.get(token)?;
        let mut out = String::with_capacity(
            usize::try_from(spooled.size.div_ceil(3).saturating_mul(4)).unwrap_or(0),
        );
        encode_chunks(spooled.chunks.iter().map(Bytes::as_ref), &mut out);
        Some(out)
    }

    fn insert(&self, token: String, spooled: Spooled) {
        self.lock().insert(token, spooled);
    }

    fn remove(&self, tokens: &[String]) {
        let mut held = self.lock();
        for token in tokens {
            held.remove(token);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Spooled>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Gives back what a request spooled and its commit did not take, when the
/// request ends.
pub struct SpoolGuard {
    spools: Spools,
    tokens: Vec<String>,
}

impl std::fmt::Debug for SpoolGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpoolGuard")
            .field("blobs", &self.tokens.len())
            .finish_non_exhaustive()
    }
}

impl SpoolGuard {
    /// The body `rewritten` was read from: each placeholder of this guard's
    /// blobs replaced by the text it stands for, for a refusal that names a
    /// position in the body as it came.
    #[must_use]
    pub fn original(&self, rewritten: &Bytes) -> Bytes {
        let mut out = rewritten.to_vec();
        for token in &self.tokens {
            let name = format!("{PLACEHOLDER}{token}");
            let (Some(at), Some(text)) = (
                out.windows(name.len()).position(|w| w == name.as_bytes()),
                self.spools.text_of(&name),
            ) else {
                continue;
            };
            out.splice(at..at + name.len(), text.into_bytes());
        }
        Bytes::from(out)
    }

    /// Whether the body spooled any blob.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }
}

impl Drop for SpoolGuard {
    fn drop(&mut self) {
        self.spools.remove(&self.tokens);
    }
}

/// Where the scanner is in the JSON text.
#[derive(Debug)]
enum Mode {
    /// Between strings.
    Structure,
    /// In an object member's name: how much of `data` it has matched, whether
    /// it still can, and whether the last character escaped the next.
    Key {
        matched: usize,
        same: bool,
        escape: bool,
    },
    /// In a string copied as it is.
    Verbatim { escape: bool },
    /// In the string a `data` member holds.
    Data(Box<DataString>),
}

/// The open containers, innermost last.
#[derive(Debug, Clone, Copy)]
enum Container {
    /// An object, and whether its next string is a member name.
    Object { expect_key: bool },
    /// An array.
    Array,
}

/// A `data` string being read.
#[derive(Debug, Default)]
struct DataString {
    /// The text read while it is still short enough to stay inline.
    prefix: Vec<u8>,
    /// Whether it is being spooled.
    spooling: bool,
    /// The base64 characters not yet decoded.
    window: Vec<u8>,
    /// Whether a decoded group carried padding, so nothing may follow.
    padded: bool,
    hasher: Sha256,
    size: u64,
    chunks: Vec<Bytes>,
    current: Vec<u8>,
}

/// A canonical JSON request body read as it streams in, its large `data`
/// strings spooled.
pub struct BodySpool {
    spools: Spools,
    /// The base64 length past which a `data` string decodes past the
    /// threshold.
    limit: usize,
    out: Vec<u8>,
    stack: Vec<Container>,
    mode: Mode,
    /// Whether the last member name was `data`.
    key_is_data: bool,
    /// Whether the next value is the value of a `data` member.
    data_value_next: bool,
    tokens: Vec<String>,
}

impl std::fmt::Debug for BodySpool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BodySpool")
            .field("rewritten", &self.out.len())
            .field("blobs", &self.tokens.len())
            .finish_non_exhaustive()
    }
}

impl BodySpool {
    /// A spool over `spools` for values that decode past `threshold` bytes,
    /// with room for a rewritten body of `capacity` bytes.
    pub(super) fn new(spools: Spools, threshold: usize, capacity: usize) -> Self {
        Self {
            spools,
            limit: threshold.div_euclid(3).saturating_add(2).saturating_mul(4),
            out: Vec::with_capacity(capacity),
            stack: Vec::new(),
            mode: Mode::Structure,
            key_is_data: false,
            data_value_next: false,
            tokens: Vec::new(),
        }
    }

    /// Reads the next bytes of the body.
    pub fn feed(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            let used = match std::mem::replace(&mut self.mode, Mode::Structure) {
                Mode::Structure => self.structure(bytes),
                Mode::Key {
                    matched,
                    same,
                    escape,
                } => self.key(bytes, matched, same, escape),
                Mode::Verbatim { escape } => self.verbatim(bytes, escape),
                Mode::Data(data) => self.data(bytes, data),
            };
            bytes = bytes.get(used..).unwrap_or_default();
        }
    }

    /// The rewritten body, and the guard that gives back what the commit does
    /// not take.
    ///
    /// A body that ends inside a spooled string gives that string back as
    /// text, so the body's own decode refuses it as it would have.
    #[must_use]
    pub fn finish(mut self) -> (Bytes, SpoolGuard) {
        if let Mode::Data(data) = std::mem::replace(&mut self.mode, Mode::Structure) {
            self.give_back(&data);
        }
        let guard = SpoolGuard {
            spools: self.spools.clone(),
            tokens: std::mem::take(&mut self.tokens),
        };
        (Bytes::from(std::mem::take(&mut self.out)), guard)
    }

    /// Reads structure up to and including the next string's opening quote.
    fn structure(&mut self, bytes: &[u8]) -> usize {
        for (at, &b) in bytes.iter().enumerate() {
            self.out.push(b);
            match b {
                b'"' => {
                    let is_key = matches!(
                        self.stack.last(),
                        Some(Container::Object { expect_key: true })
                    );
                    if is_key {
                        if let Some(Container::Object { expect_key }) = self.stack.last_mut() {
                            *expect_key = false;
                        }
                        self.mode = Mode::Key {
                            matched: 0,
                            same: true,
                            escape: false,
                        };
                    } else if std::mem::take(&mut self.data_value_next) {
                        self.mode = Mode::Data(Box::default());
                    } else {
                        self.mode = Mode::Verbatim { escape: false };
                    }
                    return at + 1;
                }
                b'{' => {
                    self.stack.push(Container::Object { expect_key: true });
                    self.data_value_next = false;
                }
                b'[' => {
                    self.stack.push(Container::Array);
                    self.data_value_next = false;
                }
                b'}' | b']' => {
                    self.stack.pop();
                    self.data_value_next = false;
                }
                b',' => {
                    if let Some(Container::Object { expect_key }) = self.stack.last_mut() {
                        *expect_key = true;
                    }
                    self.data_value_next = false;
                }
                b':' => self.data_value_next = std::mem::take(&mut self.key_is_data),
                b' ' | b'\t' | b'\n' | b'\r' => {}
                _ => self.data_value_next = false,
            }
        }
        bytes.len()
    }

    /// Reads a member name up to and including its closing quote.
    fn key(&mut self, bytes: &[u8], mut matched: usize, mut same: bool, mut escape: bool) -> usize {
        for (at, &b) in bytes.iter().enumerate() {
            self.out.push(b);
            if escape {
                escape = false;
                same = false;
            } else if b == b'\\' {
                escape = true;
                same = false;
            } else if b == b'"' {
                self.key_is_data = same && matched == b"data".len();
                return at + 1;
            } else {
                same = same && b"data".get(matched) == Some(&b);
                matched = matched.saturating_add(1);
            }
        }
        self.mode = Mode::Key {
            matched,
            same,
            escape,
        };
        bytes.len()
    }

    /// Copies a string up to and including its closing quote.
    fn verbatim(&mut self, bytes: &[u8], mut escape: bool) -> usize {
        for (at, &b) in bytes.iter().enumerate() {
            self.out.push(b);
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                return at + 1;
            }
        }
        self.mode = Mode::Verbatim { escape };
        bytes.len()
    }

    /// Reads a `data` string: kept as text while it is short, spooled once it
    /// decodes past the threshold, given back as text when it cannot be.
    fn data(&mut self, bytes: &[u8], mut data: Box<DataString>) -> usize {
        let end = bytes.iter().position(|&b| b == b'"' || b == b'\\');
        let (run, stop) = match end {
            Some(at) => (bytes.get(..at).unwrap_or_default(), bytes.get(at).copied()),
            None => (bytes, None),
        };
        if data.spooling {
            data.window.extend_from_slice(run);
        } else {
            data.prefix.extend_from_slice(run);
            if data.prefix.len() >= self.limit {
                data.spooling = true;
                data.window = std::mem::take(&mut data.prefix);
            }
        }
        if data.spooling && !Self::decode_whole_windows(&mut data) {
            return self.fall_back(&data, bytes, run.len());
        }
        match stop {
            None => {
                self.mode = Mode::Data(data);
                bytes.len()
            }
            Some(b'"') => {
                let used = run.len() + 1;
                if !data.spooling {
                    self.out.extend_from_slice(&data.prefix);
                    self.out.push(b'"');
                    return used;
                }
                if !self.close(&mut data) {
                    self.give_back(&data);
                }
                self.out.push(b'"');
                used
            }
            // An escape: the string is given back and copied as it comes.
            Some(_) => self.fall_back(&data, bytes, run.len()),
        }
    }

    /// Gives `data` back as text and copies the rest of the string from
    /// `bytes`, past the `read` bytes `data` already holds.
    fn fall_back(&mut self, data: &DataString, bytes: &[u8], read: usize) -> usize {
        self.give_back(data);
        read + self.verbatim(bytes.get(read..).unwrap_or_default(), false)
    }

    /// Decodes every whole window `data` holds; `false` when the text is not
    /// standard base64 the spool can reproduce.
    fn decode_whole_windows(data: &mut DataString) -> bool {
        // NOTE: our own design (#5955), the text is decoded in place and moved
        // once, since a frame can hold many windows.
        let mut text = std::mem::take(&mut data.window);
        let mut used = 0;
        let mut whole = true;
        for window in text.as_chunks::<WINDOW>().0 {
            if data.padded || !decode_into(data, window) {
                whole = false;
                break;
            }
            used += WINDOW;
        }
        text.drain(..used);
        data.window = text;
        whole
    }

    /// Decodes what is left at the string's end and spools the blob; `false`
    /// when the text is not standard base64 the spool can reproduce.
    fn close(&mut self, data: &mut DataString) -> bool {
        if data.padded || !data.window.len().is_multiple_of(4) {
            return false;
        }
        let window = std::mem::take(&mut data.window);
        if !decode_into(data, &window) {
            data.window = window;
            return false;
        }
        let current = std::mem::take(&mut data.current);
        if !current.is_empty() {
            data.chunks.push(Bytes::from(current));
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "the token is a secret name, never a key: it wants v4's randomness"
        )]
        let token = uuid::Uuid::new_v4().to_string();
        self.out.extend_from_slice(PLACEHOLDER.as_bytes());
        self.out.extend_from_slice(token.as_bytes());
        let hasher = std::mem::take(&mut data.hasher);
        self.spools.insert(
            token.clone(),
            Spooled {
                digest: hasher.finalize().into(),
                size: data.size,
                chunks: std::mem::take(&mut data.chunks),
            },
        );
        self.tokens.push(token);
        true
    }

    /// Writes `data` back as the text it was read from.
    fn give_back(&mut self, data: &DataString) {
        if data.spooling {
            let mut text = String::new();
            let decoded = data.chunks.iter().map(Bytes::as_ref);
            encode_chunks(decoded.chain([data.current.as_slice()]), &mut text);
            self.out.extend_from_slice(text.as_bytes());
            self.out.extend_from_slice(&data.window);
        } else {
            self.out.extend_from_slice(&data.prefix);
        }
    }
}

/// Encodes bytes that arrive in chunks of any length as one base64 text.
fn encode_chunks<'a>(chunks: impl Iterator<Item = &'a [u8]>, out: &mut String) {
    let mut carry: Vec<u8> = Vec::with_capacity(3);
    for chunk in chunks {
        let mut rest = chunk;
        if !carry.is_empty() {
            let (head, tail) = rest.split_at((3 - carry.len()).min(rest.len()));
            carry.extend_from_slice(head);
            rest = tail;
            if carry.len() < 3 {
                continue;
            }
            b64().encode_string(&carry, out);
            carry.clear();
        }
        let (whole, tail) = rest.split_at(rest.len() - rest.len() % 3);
        b64().encode_string(whole, out);
        carry.extend_from_slice(tail);
    }
    b64().encode_string(&carry, out);
}

/// Decodes `window`, a whole number of 4-character groups, into `data`;
/// `false` when it is not standard padded base64.
fn decode_into(data: &mut DataString, window: &[u8]) -> bool {
    let mut decoded = Vec::with_capacity(window.len().div_euclid(4).saturating_mul(3));
    if b64().decode_vec(window, &mut decoded).is_err() {
        return false;
    }
    data.padded = window.last() == Some(&b'=');
    data.hasher.update(&decoded);
    data.size = data.size.saturating_add(super::blob::len64(decoded.len()));
    let mut rest: &[u8] = &decoded;
    while !rest.is_empty() {
        if data.current.capacity() == 0 {
            data.current = Vec::with_capacity(CHUNK);
        }
        let room = CHUNK - data.current.len();
        let (head, tail) = rest.split_at(room.min(rest.len()));
        data.current.extend_from_slice(head);
        rest = tail;
        if data.current.len() == CHUNK {
            data.chunks
                .push(Bytes::from(std::mem::take(&mut data.current)));
        }
    }
    true
}

#[cfg(test)]
#[path = "spool/tests.rs"]
mod tests;
