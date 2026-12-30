// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The simplified-path (FLAT key) model: parsing and printing only.
//!
//! `simplified_formats/master04-basic_concepts.adoc` §Field Identifiers, §RM
//! Attributes prefix: `vital_signs/body_temperature:0/any_event:0/temperature|magnitude`.

use std::fmt::{Display, Formatter};

use crate::flat::error::FlatError;

/// One `/`-separated path step: a name plus an optional zero-based instance
/// index (`master04 §Instance Indexing`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Segment {
    /// The node identifier (a Web-Template node id, `ctx`, or a `_`-prefixed
    /// RM attribute name).
    pub name: String,
    /// The `:i` instance index, when present.
    pub index: Option<u32>,
}

impl Segment {
    /// Whether this segment addresses an optional RM attribute
    /// (`master04 §RM Attributes prefix`).
    #[must_use]
    pub fn is_rm_attribute(&self) -> bool {
        self.name.starts_with('_')
    }
}

/// One `|`-separated attribute suffix part, with an optional `:i` index
/// (`master06 §Participation`: `ctx/participation_identifiers:1|issuer:0`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Suffix {
    /// The suffix name (without the pipe).
    pub name: String,
    /// The `:i` index, when present.
    pub index: Option<u32>,
}

/// A parsed FLAT key: the segment path plus any suffix chain.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FlatKey {
    /// The `/`-separated segments, in order.
    pub segments: Vec<Segment>,
    /// The `|`-separated suffix chain on the final segment (usually zero or
    /// one entry; `_link:0|meaning|code` produces two).
    pub suffixes: Vec<Suffix>,
}

impl FlatKey {
    /// Whether this key belongs to the context namespace
    /// (`master04 §Context`: context fields MUST use the `ctx/` prefix).
    #[must_use]
    pub fn is_ctx(&self) -> bool {
        self.segments.first().is_some_and(|s| s.name == "ctx")
    }

    /// Parse a FLAT key.
    ///
    /// # Errors
    /// [`FlatError::MalformedPath`] on empty keys, empty segments or suffix
    /// names, or a non-numeric `:index`.
    pub fn parse(key: &str) -> Result<Self, FlatError> {
        let (segment_part, suffix_part) = halves(key);
        let segments = segments(key, segment_part)
            .map(|part| {
                part.map(|(name, index)| Segment {
                    name: name.to_owned(),
                    index,
                })
            })
            .collect::<Result<_, _>>()?;
        let suffixes = suffix_part
            .into_iter()
            .flat_map(|part| suffixes(key, part))
            .map(|part| {
                part.map(|(name, index)| Suffix {
                    name: name.to_owned(),
                    index,
                })
            })
            .collect::<Result<_, _>>()?;
        Ok(Self { segments, suffixes })
    }
}

impl Display for FlatKey {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        for (i, seg) in self.segments.iter().enumerate() {
            if i > 0 {
                f.write_str("/")?;
            }
            f.write_str(&seg.name)?;
            if let Some(idx) = seg.index {
                write!(f, ":{idx}")?;
            }
        }
        for suffix in &self.suffixes {
            write!(f, "|{}", suffix.name)?;
            if let Some(idx) = suffix.index {
                write!(f, ":{idx}")?;
            }
        }
        Ok(())
    }
}

/// The largest accepted `:i` instance index (no openEHR spec governs this: our
/// own resource bound).
pub const MAX_INSTANCE_INDEX: u32 = 65_535;

/// The most segments one key names (no openEHR spec governs this: our own
/// resource bound). A STRUCTURED document, whose JSON nests 128 levels at most,
/// states about half as many.
pub const MAX_SEGMENTS: usize = 128;

/// The segment path of `key`, and its suffix chain when it has one.
pub(crate) fn halves(key: &str) -> (&str, Option<&str>) {
    match key.split_once('|') {
        Some((segments, suffixes)) => (segments, Some(suffixes)),
        None => (key, None),
    }
}

/// The name and index of one part of a key, or the refusal of the key.
type Part<'a> = Result<(&'a str, Option<u32>), FlatError>;

/// The segments of `path`, the segment path of `key`, read as they are taken.
/// A segment that reads allocates nothing.
pub(crate) fn segments<'a>(key: &str, path: &'a str) -> impl Iterator<Item = Part<'a>> {
    let empty = if key.is_empty() {
        "empty key"
    } else {
        "empty path segment"
    };
    path.split('/').enumerate().map(move |(at, raw)| {
        if at >= MAX_SEGMENTS {
            return Err(FlatError::MalformedPath {
                path: format!("{}...", key.chars().take(MAX_SEGMENTS).collect::<String>()),
                reason: format!("it names more than {MAX_SEGMENTS} segments"),
            });
        }
        split_index(raw, key, empty)
    })
}

/// The suffixes of `chain`, the suffix chain of `key`, as [`segments`].
pub(crate) fn suffixes<'a>(key: &str, chain: &'a str) -> impl Iterator<Item = Part<'a>> {
    chain
        .split('|')
        .map(move |raw| split_index(raw, key, "empty attribute suffix"))
}

/// Split a trailing `:<digits>` index off a segment or suffix part; node ids
/// cannot contain `:` (`master04 §Node ID Generation Rules`). `empty` is the
/// reason an empty part is refused with.
fn split_index<'a>(raw: &'a str, whole_key: &str, empty: &str) -> Part<'a> {
    if raw.is_empty() {
        return Err(FlatError::MalformedPath {
            path: whole_key.to_owned(),
            reason: empty.to_owned(),
        });
    }
    match raw.split_once(':') {
        None => Ok((raw, None)),
        Some((name, idx)) => {
            if name.is_empty() {
                return Err(FlatError::MalformedPath {
                    path: whole_key.to_owned(),
                    reason: "empty name before ':'".to_owned(),
                });
            }
            // The offending lexeme is already in the error message; a
            // `ParseIntError` adds nothing to it.
            let Ok(parsed) = idx.parse::<u32>() else {
                return Err(FlatError::MalformedPath {
                    path: whole_key.to_owned(),
                    reason: format!("non-numeric instance index {idx:?}"),
                });
            };
            if parsed > MAX_INSTANCE_INDEX {
                return Err(FlatError::MalformedPath {
                    path: whole_key.to_owned(),
                    reason: format!(
                        "instance index {parsed} exceeds the supported maximum {MAX_INSTANCE_INDEX}"
                    ),
                });
            }
            Ok((name, Some(parsed)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_leaf_with_suffix() {
        // master04 §Flat format example key.
        let k = FlatKey::parse("vital_signs/body_temperature:0/any_event:0/temperature|magnitude")
            .unwrap();
        assert_eq!(k.segments.len(), 4);
        assert_eq!(k.segments[1].name, "body_temperature");
        assert_eq!(k.segments[1].index, Some(0));
        assert_eq!(k.segments[3].name, "temperature");
        assert_eq!(k.segments[3].index, None);
        assert_eq!(k.suffixes.len(), 1);
        assert_eq!(k.suffixes[0].name, "magnitude");
        assert!(!k.is_ctx());
    }

    #[test]
    fn parses_rm_attribute_and_suffix_chain() {
        // master04 §RM Attributes prefix example: a chained suffix on an
        // indexed `_link` RM attribute.
        let k = FlatKey::parse("path/observation:0/_link:0|meaning|code").unwrap();
        assert_eq!(k.segments[2].name, "_link");
        assert_eq!(k.segments[2].index, Some(0));
        assert!(k.segments[2].is_rm_attribute());
        assert_eq!(
            k.suffixes,
            vec![
                Suffix {
                    name: "meaning".to_owned(),
                    index: None
                },
                Suffix {
                    name: "code".to_owned(),
                    index: None
                }
            ]
        );
    }

    #[test]
    fn parses_ctx_suffix_index() {
        // master06 §Participation non-compact identifiers.
        let k = FlatKey::parse("ctx/participation_identifiers:1|issuer:0").unwrap();
        assert!(k.is_ctx());
        assert_eq!(k.segments[1].index, Some(1));
        assert_eq!(k.suffixes[0].name, "issuer");
        assert_eq!(k.suffixes[0].index, Some(0));
    }

    #[test]
    fn display_round_trips() {
        for key in [
            "ctx/language",
            "vital_signs/body_temperature:0/any_event:0/temperature|magnitude",
            "path/observation:0/_link:0|meaning|code",
            "ctx/participation_identifiers:1|issuer:0",
            "vital_signs/temperature:0/value/_normal_range/lower|magnitude",
        ] {
            assert_eq!(FlatKey::parse(key).unwrap().to_string(), key);
        }
    }

    #[test]
    fn rejects_malformed() {
        for bad in ["", "a//b", "a|", "a:x", "a/:0", "a|code:x"] {
            assert!(
                matches!(FlatKey::parse(bad), Err(FlatError::MalformedPath { .. })),
                "expected malformed: {bad}"
            );
        }
    }

    #[test]
    fn a_key_names_a_limited_number_of_segments() {
        let most = vec!["a"; MAX_SEGMENTS].join("/");
        assert_eq!(FlatKey::parse(&most).unwrap().segments.len(), MAX_SEGMENTS);
        assert!(matches!(
            FlatKey::parse(&format!("{most}/a")),
            Err(FlatError::MalformedPath { .. })
        ));
    }
}
