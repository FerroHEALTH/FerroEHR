// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Content coding of a read: whether the gzip member a body was stored as
//! goes out as it is, under `Content-Encoding: gzip` (RFC 9110 §8.4.1), in
//! place of the coding the response compression would apply.

use http::{HeaderMap, header};

/// Whether a read serves the gzip member its body was stored as: when the
/// response compression `[server]` configures is on and the body reaches its
/// threshold, so a stored member replaces the coding that layer would apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Precompressed {
    /// The smallest body the response compression codes; `None` when it is off.
    min_size: Option<u64>,
}

impl Precompressed {
    /// The policy of the `[server]` section `server`.
    pub(crate) fn of(server: &ferrohealth_server::section::ServerSection) -> Self {
        Self {
            min_size: server
                .compression
                .then(|| server.compression_min_size.bytes()),
        }
    }

    /// Whether a read's representation varies with `Accept-Encoding`: while
    /// the response compression is on, so a `304` names the field as the
    /// `200` would (RFC 9110 §15.4.5).
    pub(crate) fn varies(self) -> bool {
        self.min_size.is_some()
    }

    /// Whether a body of `len` bytes goes out as its stored gzip member to
    /// the client whose `Accept-Encoding` is in `headers`.
    pub(crate) fn serves(self, headers: &HeaderMap, len: usize) -> bool {
        let reaches = |min: u64| u64::try_from(len).is_ok_and(|len| len >= min);
        self.min_size.is_some_and(reaches) && gzip_preferred(headers)
    }
}

/// The weight, in thousandths, `Accept-Encoding` gives each coding the
/// response compression offers: gzip, br and identity (RFC 9110 §12.5.3).
#[derive(Debug, Default)]
struct Weights {
    gzip: Option<u16>,
    br: Option<u16>,
    identity: Option<u16>,
    any: Option<u16>,
}

/// Whether `Accept-Encoding` admits gzip at a weight no other coding the
/// response compression offers exceeds (RFC 9110 §12.5.3: `x-gzip` is gzip,
/// `*` weighs every coding not named, `q=0` refuses one).
///
/// NOTE: our own design (#7558), gzip wins a tie with br because the stored member costs no compression.
fn gzip_preferred(headers: &HeaderMap) -> bool {
    let mut w = Weights::default();
    let members = headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','));
    for member in members {
        let mut parts = member.split(';');
        let coding = parts.next().unwrap_or_default().trim();
        let Some(q) = weight(parts) else {
            continue;
        };
        let slot = if coding.eq_ignore_ascii_case("gzip") || coding.eq_ignore_ascii_case("x-gzip") {
            &mut w.gzip
        } else if coding.eq_ignore_ascii_case("br") {
            &mut w.br
        } else if coding.eq_ignore_ascii_case("identity") {
            &mut w.identity
        } else if coding == "*" {
            &mut w.any
        } else {
            continue;
        };
        *slot = Some(slot.map_or(q, |held| held.max(q)));
    }
    let gzip = w.gzip.or(w.any).unwrap_or(0);
    let rival = w.br.or(w.any).max(w.identity.or(w.any)).unwrap_or(0);
    gzip > 0 && gzip >= rival
}

/// The `q` weight of one `Accept-Encoding` member's parameters in
/// thousandths, 1000 when it names none; `None` for a malformed weight,
/// which the member then does not count.
fn weight<'a>(parameters: impl Iterator<Item = &'a str>) -> Option<u16> {
    let mut q = 1000;
    for parameter in parameters {
        let (name, value) = parameter.split_once('=')?;
        if !name.trim().eq_ignore_ascii_case("q") {
            continue;
        }
        q = qvalue(value.trim())?;
    }
    Some(q)
}

/// A `qvalue` (RFC 9110 §12.4.2): `0` or `1` with at most three decimals,
/// never above 1, in thousandths.
fn qvalue(text: &str) -> Option<u16> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    if fraction.len() > 3 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let thousandths = format!("{fraction:0<3}").parse::<u16>().ok()?;
    match whole {
        "0" => Some(thousandths),
        "1" if thousandths == 0 => Some(1000),
        _ => None,
    }
}

#[cfg(test)]
#[path = "coding_tests.rs"]
mod tests;
