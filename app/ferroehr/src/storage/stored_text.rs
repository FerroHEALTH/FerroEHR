// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A stored body's text, held in the row that carried it (#6328), and the
//! one gzip member a clinical `version.body` is stored as (#7558).
//!
//! A read keeps the column's bytes where the driver received them, so a
//! response body takes them with no copy and no UTF-8 check; a consumer that
//! parses the text reads it as bytes, or checks it once with
//! [`StoredText::text`]. The clinical schema stores `version.body` as one
//! gzip member (`bytea`, RFC 1952) and the party schema as `text`; every
//! reader goes through [`StoredText::of_row`] or [`body_of`], which read
//! either by the column's type, and every writer through [`stored_body`].
//! No openEHR spec governs how the server stores or moves the bytes: our own
//! design.

use std::io::{Read as _, Write as _};
use std::str::Utf8Error;

use bytes::Bytes;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use sqlx::postgres::PgRow;
use sqlx::{Column as _, Row, TypeInfo as _, ValueRef as _};

use crate::storage::error::StorageError;

/// The text of a stored body, shared without copying, with the gzip member it
/// was stored as when the column holds one.
#[derive(Clone, PartialEq, Eq)]
pub struct StoredText {
    text: Bytes,
    gzip: Option<Bytes>,
}

impl StoredText {
    /// The text of the column `column` of `row`, `None` when it is `NULL`;
    /// a `bytea` column holds one gzip member and is inflated, and a `text`
    /// column is kept for as long as the text is.
    ///
    /// # Errors
    /// [`StorageError::Database`] when `row` has no such column;
    /// [`StorageError::BodyInflate`] when a gzip member does not inflate.
    pub fn of_row(row: PgRow, column: &str) -> Result<Option<Self>, StorageError> {
        let at = row.try_column(column)?.ordinal();
        let raw = row.try_get_raw(at)?;
        if raw.is_null() {
            return Ok(None);
        }
        let compressed = raw.type_info().name() == "BYTEA";
        let held = Bytes::from_owner(Column { row, at });
        if compressed {
            let text = Bytes::from(inflate(&held)?);
            return Ok(Some(Self {
                text,
                gzip: Some(held),
            }));
        }
        Ok(Some(Self {
            text: held,
            gzip: None,
        }))
    }

    /// The bytes of the text.
    #[must_use]
    pub fn bytes(&self) -> &Bytes {
        &self.text
    }

    /// The gzip member the text was stored as, `None` for a `text` column.
    #[must_use]
    pub fn gzip(&self) -> Option<&Bytes> {
        self.gzip.as_ref()
    }

    /// The text as a string.
    ///
    /// # Errors
    /// The [`Utf8Error`] of bytes that are no UTF-8, which the store never
    /// holds.
    pub fn text(&self) -> Result<&str, Utf8Error> {
        std::str::from_utf8(&self.text)
    }

    /// The length of the text in bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.text.len()
    }

    /// Whether the text is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

impl From<String> for StoredText {
    fn from(text: String) -> Self {
        Self {
            text: Bytes::from(text),
            gzip: None,
        }
    }
}

impl From<&str> for StoredText {
    fn from(text: &str) -> Self {
        Self {
            text: Bytes::copy_from_slice(text.as_bytes()),
            gzip: None,
        }
    }
}

impl std::fmt::Debug for StoredText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // NOTE: our own design (#6328), a stored body is clinical content and never formatted.
        f.debug_tuple("StoredText").field(&self.text.len()).finish()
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
        let text = inflate(member)?;
        return String::from_utf8(text)
            .map(Some)
            .map_err(|e| StorageError::BodyInflate(std::io::Error::other(e)));
    }
    Ok(Some(row.try_get(at)?))
}

/// Binds `text`, `None` for a logical delete, as the next parameter of
/// `query` in the type the schema of `kind` stores it in.
///
/// A clinical kind's body is one gzip member (`bytea`) and a party kind's
/// the text itself; each schema's statements run only on its own pool, so
/// one statement text serves both.
///
/// # Errors
/// [`StorageError::BodyDeflate`] when the encoder fails.
pub fn bind_body<'q>(
    query: sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>,
    kind: &str,
    text: Option<&'q str>,
) -> Result<sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>, StorageError> {
    Ok(match (is_clinical(kind), text) {
        (true, Some(text)) => query.bind(deflate(text.as_bytes())?),
        (true, None) => query.bind(None::<Vec<u8>>),
        (false, text) => query.bind(text),
    })
}

/// Whether versions of `kind` live in the clinical schema, whose `body` is a
/// gzip member.
#[must_use]
pub fn is_clinical(kind: &str) -> bool {
    crate::storage::ddl_template::CLINICAL.kinds.contains(&kind)
}

/// One gzip member of `text` (RFC 1952), with no file name and no time, so
/// the same text always gives the same bytes.
///
/// # Errors
/// [`StorageError::BodyDeflate`] when the encoder fails.
pub fn deflate(text: &[u8]) -> Result<Vec<u8>, StorageError> {
    let mut encoder = GzEncoder::new(Vec::with_capacity(text.len() >> 2), Compression::default());
    encoder
        .write_all(text)
        .and_then(|()| encoder.finish())
        .map_err(StorageError::BodyDeflate)
}

/// The text one gzip member holds.
///
/// # Errors
/// [`StorageError::BodyInflate`] when `member` is no gzip member.
pub fn inflate(member: &[u8]) -> Result<Vec<u8>, StorageError> {
    let mut text = Vec::with_capacity(member.len().saturating_mul(5));
    GzDecoder::new(member)
        .read_to_end(&mut text)
        .map_err(StorageError::BodyInflate)?;
    Ok(text)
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
