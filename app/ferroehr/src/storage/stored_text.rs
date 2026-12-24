// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A stored body's text, held in the row that carried it (#6328), and the
//! one gzip member a clinical `version.body` is stored as (#7558).
//!
//! A read keeps the column's bytes where the driver received them, so a
//! response body takes them with no copy and no UTF-8 check; a consumer that
//! parses the text reads it as bytes, or checks it once with
//! [`StoredText::text`]. A gzip member is inflated when its text is first
//! asked for, so a read that serves the member as stored inflates at most the
//! head it checks. The clinical schema stores `version.body` as one
//! gzip member (`bytea`, RFC 1952) and the party schema as `text`; every
//! reader goes through [`StoredText::of_row`] or [`body_of`], which read
//! either by the column's type, and every writer through [`bind_body`].
//! No openEHR spec governs how the server stores or moves the bytes: our own
//! design.

use std::sync::OnceLock;

use bytes::Bytes;
use sqlx::postgres::PgRow;
use sqlx::{Column as _, Row, TypeInfo as _, ValueRef as _};

use crate::storage::error::StorageError;
use crate::telemetry::stage::{self, Stage};

/// The text of a stored body, shared without copying, with the gzip member it
/// was stored as when the column holds one.
#[derive(Clone, PartialEq, Eq)]
pub struct StoredText(Held);

/// The bytes [`StoredText::with_head`] reads.
pub const HEAD: usize = 2048;

/// How a [`StoredText`] holds its text.
#[derive(Clone)]
enum Held {
    /// The text itself.
    Text(Bytes),
    /// A gzip member, with its text once a consumer asked for it.
    Gzip {
        member: Bytes,
        text: OnceLock<Bytes>,
    },
}

impl PartialEq for Held {
    /// Two bodies are equal when they hold the same stored bytes in the same
    /// form.
    fn eq(&self, other: &Self) -> bool {
        self.stored() == other.stored()
    }
}

impl Held {
    /// Whether the body is a gzip member, and the bytes stored.
    fn stored(&self) -> (bool, &Bytes) {
        match self {
            Self::Text(text) => (false, text),
            Self::Gzip { member, .. } => (true, member),
        }
    }
}

impl Eq for Held {}

impl StoredText {
    /// The text of the column `column` of `row`, `None` when it is `NULL`;
    /// a `bytea` column holds one gzip member, inflated when its text is
    /// first asked for, and a `text` column is kept for as long as the text
    /// is.
    ///
    /// # Errors
    /// [`StorageError::Database`] when `row` has no such column.
    pub fn of_row(row: PgRow, column: &str) -> Result<Option<Self>, StorageError> {
        let at = row.try_column(column)?.ordinal();
        let raw = row.try_get_raw(at)?;
        if raw.is_null() {
            return Ok(None);
        }
        let compressed = raw.type_info().name() == "BYTEA";
        let held = Bytes::from_owner(Column { row, at });
        Ok(Some(if compressed {
            Self::of_member(held)
        } else {
            Self(Held::Text(held))
        }))
    }

    /// The gzip member `member`, its text inflated when first asked for.
    #[must_use]
    pub fn of_member(member: Bytes) -> Self {
        Self(Held::Gzip {
            member,
            text: OnceLock::new(),
        })
    }

    /// The text the gzip member `member` holds, kept beside it.
    ///
    /// # Errors
    /// [`StorageError::BodyInflate`] when `member` does not inflate.
    pub fn of_gzip(member: Bytes) -> Result<Self, StorageError> {
        let text =
            Bytes::from(crate::storage::gzip::inflate(&member).map_err(StorageError::BodyInflate)?);
        Ok(Self(Held::Gzip {
            member,
            text: OnceLock::from(text),
        }))
    }

    /// The bytes of the text, a gzip member inflated on first use.
    ///
    /// # Errors
    /// [`StorageError::BodyInflate`] when the gzip member does not inflate.
    pub fn bytes(&self) -> Result<&Bytes, StorageError> {
        match &self.0 {
            Held::Text(text) => Ok(text),
            Held::Gzip { member, text } => {
                if let Some(text) = text.get() {
                    return Ok(text);
                }
                let inflated =
                    crate::storage::gzip::inflate(member).map_err(StorageError::BodyInflate)?;
                Ok(text.get_or_init(|| Bytes::from(inflated)))
            }
        }
    }

    /// `f` over the first [`HEAD`] bytes of the text, or all of a shorter
    /// one, inflating no more of a gzip member than they take, onto the stack.
    ///
    /// # Errors
    /// [`StorageError::BodyInflate`] when the start of the gzip member does
    /// not inflate.
    pub fn with_head<R>(&self, f: impl FnOnce(&[u8]) -> R) -> Result<R, StorageError> {
        let whole: &[u8] = match &self.0 {
            Held::Text(text) => text,
            Held::Gzip { text, member } => {
                let Some(text) = text.get() else {
                    let mut head = [0u8; HEAD];
                    let written = crate::storage::gzip::inflate_head(member, &mut head)
                        .map_err(StorageError::BodyInflate)?;
                    return Ok(f(head.get(..written).unwrap_or(&head)));
                };
                text
            }
        };
        Ok(f(whole.get(..HEAD).unwrap_or(whole)))
    }

    /// The bytes the column held: the gzip member, or the text of a `text`
    /// column.
    #[must_use]
    pub fn stored(&self) -> &Bytes {
        self.0.stored().1
    }

    /// The gzip member the text was stored as, `None` for a `text` column.
    #[must_use]
    pub fn gzip(&self) -> Option<&Bytes> {
        match &self.0 {
            Held::Text(_) => None,
            Held::Gzip { member, .. } => Some(member),
        }
    }

    /// The length of the text in bytes, read from a gzip member's trailer
    /// when it is not inflated.
    ///
    /// # Errors
    /// [`StorageError::BodyInflate`] when the gzip member has no trailer.
    pub fn text_len(&self) -> Result<usize, StorageError> {
        match &self.0 {
            Held::Text(text) => Ok(text.len()),
            Held::Gzip { member, text } => match text.get() {
                Some(text) => Ok(text.len()),
                None => {
                    crate::storage::gzip::inflated_len(member).map_err(StorageError::BodyInflate)
                }
            },
        }
    }

    /// The bytes the body holds on the heap: the text, the gzip member, or
    /// both once a member is inflated.
    #[must_use]
    pub fn held_len(&self) -> usize {
        match &self.0 {
            Held::Text(text) => text.len(),
            Held::Gzip { member, text } => member
                .len()
                .saturating_add(text.get().map_or(0, Bytes::len)),
        }
    }

    /// The text as a string.
    ///
    /// # Errors
    /// [`StorageError::BodyInflate`] when the gzip member does not inflate;
    /// [`StorageError::BodyText`] for bytes that are no UTF-8, which the store
    /// never holds.
    pub fn text(&self) -> Result<&str, StorageError> {
        std::str::from_utf8(self.bytes()?).map_err(StorageError::BodyText)
    }
}

impl From<String> for StoredText {
    fn from(text: String) -> Self {
        Self(Held::Text(Bytes::from(text)))
    }
}

impl From<&str> for StoredText {
    fn from(text: &str) -> Self {
        Self(Held::Text(Bytes::copy_from_slice(text.as_bytes())))
    }
}

impl std::fmt::Debug for StoredText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // NOTE: our own design (#6328), a stored body is clinical content and never formatted.
        let held = match &self.0 {
            Held::Text(_) => "text",
            Held::Gzip { .. } => "gzip",
        };
        f.debug_tuple("StoredText").field(&held).finish()
    }
}

/// The text of the body column `column` of `row` as a string, `None` when it
/// is `NULL`, read as [`StoredText::of_row`] reads it.
///
/// # Errors
/// [`StorageError::Database`] when `row` has no such column;
/// [`StorageError::BodyInflate`] when a gzip member does not inflate or the
/// text is no UTF-8.
pub fn body_of(row: &PgRow, column: &str) -> Result<Option<String>, StorageError> {
    let at = row.try_column(column)?.ordinal();
    let raw = row.try_get_raw(at)?;
    if raw.is_null() {
        return Ok(None);
    }
    if raw.type_info().name() == "BYTEA" {
        let member: &[u8] = row.try_get(at)?;
        let text = crate::storage::gzip::inflate(member).map_err(StorageError::BodyInflate)?;
        return String::from_utf8(text)
            .map(Some)
            .map_err(|e| StorageError::BodyText(e.utf8_error()));
    }
    Ok(Some(row.try_get(at)?))
}

/// Binds `text`, `None` for a logical delete, as the next parameter of
/// `query` in the type the schema of `kind` stores it in.
///
/// A clinical kind's body is one gzip member (`bytea`) and a party kind's
/// the text itself; each schema's statements run only on its own pool, so
/// one statement text serves both.
pub fn bind_body<'q>(
    query: sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>,
    kind: &str,
    text: Option<&'q str>,
) -> sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments> {
    match (is_clinical(kind), text) {
        (true, Some(text)) => {
            let _stage = stage::enter(Stage::Compress);
            query.bind(crate::storage::gzip::deflate(text.as_bytes()))
        }
        (true, None) => query.bind(None::<Vec<u8>>),
        (false, text) => query.bind(text),
    }
}

/// Whether versions of `kind` live in the clinical schema, whose `body` is a
/// gzip member.
#[must_use]
pub fn is_clinical(kind: &str) -> bool {
    crate::storage::ddl_template::CLINICAL.kinds.contains(&kind)
}

/// A non-null column of a row, as the bytes the driver received.
struct Column {
    row: PgRow,
    at: usize,
}

impl AsRef<[u8]> for Column {
    #[expect(
        clippy::expect_used,
        reason = "StoredText::of_row builds a Column only for a column it read as present and \
                  non-null, and a row's columns never change"
    )]
    fn as_ref(&self) -> &[u8] {
        self.row
            .try_get_raw(self.at)
            .ok()
            .and_then(|value| value.as_bytes().ok())
            .expect("the column should have been read as non-null")
    }
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;

    use super::StoredText;
    use crate::storage::error::StorageError;
    use crate::storage::gzip::deflate;

    const TEXT: &str = r#"{"_type":"COMPOSITION","name":{"_type":"DV_TEXT","value":"Vitals"},"uid":{"_type":"OBJECT_VERSION_ID","value":"x::y::1"}}"#;

    #[test]
    fn a_member_serves_its_head_and_length_before_its_text_is_inflated() {
        let stored = StoredText::of_member(Bytes::from(deflate(TEXT.as_bytes())));
        assert_eq!(stored.text_len().unwrap(), TEXT.len());
        assert_eq!(stored.with_head(<[u8]>::to_vec).unwrap(), TEXT.as_bytes());
        assert_eq!(stored.text().unwrap(), TEXT);
        assert_eq!(stored.with_head(<[u8]>::to_vec).unwrap(), TEXT.as_bytes());
    }

    #[test]
    fn a_damaged_member_is_refused_when_its_text_is_read() {
        let mut member = deflate(TEXT.as_bytes());
        let at = member.len() - 6;
        member[at] ^= 0xff;
        let stored = StoredText::of_member(Bytes::from(member));
        assert!(matches!(stored.bytes(), Err(StorageError::BodyInflate(_))));
    }

    #[test]
    fn a_text_column_is_its_own_head_and_has_no_member() {
        let stored = StoredText::from(TEXT);
        assert!(stored.gzip().is_none());
        assert_eq!(stored.with_head(<[u8]>::len).unwrap(), TEXT.len());
        assert_eq!(stored.held_len(), TEXT.len());
    }
}
