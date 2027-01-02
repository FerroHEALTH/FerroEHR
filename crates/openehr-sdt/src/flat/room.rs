// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! How large one result may become.
//!
//! A Web Template node states its whole path and its whole id, and repeats the texts, the
//! bindings and the value set its codes name; a FLAT key repeats the ids down to its
//! datum. What is made has therefore no measure in what it is made from. No openEHR spec
//! sets a limit: these are our own design.

use std::cell::Cell;
use std::io;

use openehr_rm::v1_2::access::RmObject;

use crate::flat::error::FlatError;
use crate::flat::typed::Rendered;
use crate::flat::webtemplate::constraint::FixedName;
use crate::flat::webtemplate::model::{WebTemplateCodedValue, WebTemplateInput, WebTemplateNode};

/// The most bytes the paths, ids and repeated texts of one Web Template take, its nodes
/// included.
pub const MAX_TEMPLATE_BYTES: usize = 128 * 1024 * 1024;

/// The most bytes one answer in a Simplified Format takes, the names in the tree it is
/// written from included.
pub const MAX_ANSWER_BYTES: usize = 64 * 1024 * 1024;

/// The most bytes one build of a simplified document copies: the names, ids and labels its
/// template states once for all instances of a node, and what `ctx/` states for all of them.
pub const MAX_REPEATED_BYTES: usize = 16 * 1024 * 1024;

/// How often a node holds its own path: in itself and among its siblings.
const PATHS_OF_A_NODE: usize = 4;

/// How many lists of a node state the path of each of its attributes.
const PATHS_OF_AN_ATTRIBUTE: usize = 5;

/// How often a name of a closed list is held: by the object, by its id and in the walk.
const HOLDERS_OF_A_NAME: usize = 3;

/// What one result may still take.
///
/// Each place that adds to the result takes from it first. What does not fit is left out
/// and `check` refuses the whole, so a walk that returns no error ends without taking more.
#[derive(Debug, Clone)]
pub struct Room {
    left: Cell<usize>,
    refused: Cell<bool>,
    limit: usize,
}

impl Room {
    /// Room for `limit`.
    #[must_use]
    pub const fn of(limit: usize) -> Self {
        Self {
            left: Cell::new(limit),
            refused: Cell::new(false),
            limit,
        }
    }

    /// What there was room for at first.
    pub(crate) const fn limit(&self) -> usize {
        self.limit
    }

    /// What was taken so far.
    pub(crate) const fn taken(&self) -> usize {
        self.limit.saturating_sub(self.left.get())
    }

    /// Takes `amount`; `false` once more was asked for than there is.
    pub(crate) fn take(&self, amount: usize) -> bool {
        match self.left.get().checked_sub(amount) {
            Some(left) if !self.refused.get() => {
                self.left.set(left);
                true
            }
            _ => {
                self.refused.set(true);
                false
            }
        }
    }

    /// Takes `amount`, or refuses the result.
    ///
    /// # Errors
    /// [`FlatError::TooLarge`] once more was asked for than there is.
    pub(crate) fn fit(&self, amount: usize) -> Result<(), FlatError> {
        self.take(amount);
        self.check()
    }

    /// Takes a node with a path of `path` bytes that constrains `attributes`.
    pub(crate) fn node(&self, path: usize, attributes: usize) -> bool {
        let paths = attributes
            .saturating_mul(PATHS_OF_AN_ATTRIBUTE)
            .saturating_add(PATHS_OF_A_NODE);
        self.take(
            path.saturating_mul(paths)
                .saturating_add(size_of::<WebTemplateNode>()),
        )
    }

    /// Takes the options `inputs` list.
    pub(crate) fn options(&self, inputs: &[WebTemplateInput]) -> bool {
        let options = inputs.iter().map(|input| input.list.len()).sum::<usize>();
        self.take(options.saturating_mul(size_of::<WebTemplateCodedValue>()))
    }

    /// Takes the names in `texts` that an object admits, as often as they are held.
    pub(crate) fn names(&self, texts: &[String]) -> bool {
        let length = texts.iter().map(|text| text.len() + size_of::<FixedName>());
        self.take(length.sum::<usize>().saturating_mul(HOLDERS_OF_A_NAME))
    }

    /// Refuses a result that did not fit.
    ///
    /// # Errors
    /// [`FlatError::TooLarge`].
    pub(crate) fn check(&self) -> Result<(), FlatError> {
        if self.refused.get() {
            return Err(FlatError::TooLarge { limit: self.limit });
        }
        Ok(())
    }

    /// The JSON text of `value`, each byte taken before it is written.
    ///
    /// # Errors
    /// [`FlatError::TooLarge`] for a text that does not fit, and
    /// [`FlatError::Serialize`] for what the serializer refuses.
    pub fn json<T: serde::Serialize>(&self, value: &T) -> Result<String, FlatError> {
        let mut text = Text(self, Vec::with_capacity(1024));
        let written = serde_json::to_writer(&mut text, value);
        self.check()?;
        written?;
        String::from_utf8(text.1)
            .map_err(serde::ser::Error::custom)
            .map_err(FlatError::Serialize)
    }
}

/// The length of `object` as canonical JSON: what one more copy of it takes.
///
/// # Errors
/// [`FlatError::Serialize`] for what the serializer refuses.
pub(crate) fn json_len(object: &dyn RmObject) -> Result<usize, FlatError> {
    let mut length = Length(0);
    serde_json::to_writer(&mut length, &Rendered(object))?;
    Ok(length.0)
}

/// The bytes written to it, which it does not keep.
struct Length(usize);

impl io::Write for Length {
    fn write(&mut self, written: &[u8]) -> io::Result<usize> {
        self.0 = self.0.saturating_add(written.len());
        Ok(written.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A text and the room it is written in.
struct Text<'a>(&'a Room, Vec<u8>);

impl io::Write for Text<'_> {
    fn write(&mut self, written: &[u8]) -> io::Result<usize> {
        if !self.0.take(written.len()) {
            return Err(io::ErrorKind::OutOfMemory.into());
        }
        self.1.extend_from_slice(written);
        Ok(written.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
