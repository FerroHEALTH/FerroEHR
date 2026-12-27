// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Why a posted form gives no document.

use crate::views::form::Field;

/// Why a posted value is no value of its input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// A value outside the input's coded list.
    #[error("not a value of the list")]
    Choice,
    /// A boolean input's value other than `true` or `false`.
    #[error("not a boolean")]
    Boolean,
    /// A whole-number input's value that is no whole number.
    #[error("not a whole number")]
    Integer,
    /// A decimal input's value that is no finite number.
    #[error("not a number")]
    Decimal,
    /// A number of more decimals than the template takes.
    #[error("more decimals than the template takes")]
    Precision,
    /// A text that is no ISO 8601 date.
    #[error("not a date")]
    Date,
    /// A text that is no ISO 8601 time of a day.
    #[error("not a time")]
    Time,
    /// A text that is no ISO 8601 date with its time.
    #[error("not a date and time")]
    DateTime,
    /// A value for an element that holds one of another kind.
    #[error("the element holds a value of another kind")]
    Taken,
    /// No value for a field the template or the reference model asks one of.
    #[error("a value is required")]
    Required,
    /// A value the form has no way to write, or one for a field whose stored
    /// value it cannot carry.
    #[error("the form does not write this value")]
    Locked,
}

impl Refusal {
    /// The code the form names the refusal by.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::Choice => "choice",
            Self::Boolean => "boolean",
            Self::Integer => "integer",
            Self::Decimal => "decimal",
            Self::Precision => "precision",
            Self::Date => "date",
            Self::Time => "time",
            Self::DateTime => "dateTime",
            Self::Locked => "locked",
            Self::Required => "required",
            Self::Taken => "taken",
        }
    }
}

/// What a posted form holds that gives no FLAT document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unwritten {
    /// A key that is no input of the form.
    Unknown,
    /// The value of the input `key` is refused.
    Value {
        /// The input's FLAT key.
        key: String,
        /// Why.
        refusal: Refusal,
    },
}

impl Unwritten {
    /// The key of the input or the field it is a refusal of, `None` when it
    /// names none of the form.
    pub(crate) fn key(&self) -> Option<&str> {
        match self {
            Self::Unknown => None,
            Self::Value { key, .. } => Some(key),
        }
    }

    /// The refusal of `field` whole, drawn at its first input.
    pub(crate) fn whole(field: &Field, refusal: Refusal) -> Self {
        Self::Value {
            key: field.first_key().to_owned(),
            refusal,
        }
    }
}
