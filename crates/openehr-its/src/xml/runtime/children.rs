// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The children of an element of a complex type, read one after the other. No
//! type of the ITS-XML schemas is `mixed`, so its content is elements alone, each
//! as often as the schema says (XML Schema 1.1 Part 1 §3.4.4.2).

use super::{StartTag, XmlError, XmlEvent, XmlReader};

/// Whether `text` is only the white space a document is laid out with.
// NOTE: XML 1.0 §2.3, white space is these four characters and no other.
pub(super) fn is_layout(text: &str) -> bool {
    text.bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
}

impl<'a> XmlReader<'a> {
    /// Opens the next child element of the element being read, which realises
    /// the type `owner`; `None` once that element closes.
    ///
    /// # Errors
    /// [`XmlError::Content`] for text between the children of a sender's document,
    /// which is never quoted, and the parse errors of the document.
    pub fn child(&mut self, owner: &str) -> Result<Option<StartTag<'a>>, XmlError> {
        loop {
            self.between_children = true;
            let event = self.read();
            self.between_children = false;
            match event? {
                XmlEvent::Start(child) => return Ok(Some(child)),
                XmlEvent::End => return Ok(None),
                XmlEvent::Text(text) if !self.from_sender || is_layout(&text) => {}
                XmlEvent::Text(_) => {
                    return Err(self.refuse_open(format!(
                        "holds text beside its child elements, which {owner} does not admit"
                    )));
                }
                XmlEvent::Eof => return Err(XmlError::Parse("unexpected EOF".into())),
            }
        }
    }

    /// Refuses the element just opened when `held` in a sender's document: its one
    /// place in `owner` is taken, and keeping either occurrence would drop the other.
    /// Of a stored one the last occurrence is kept.
    ///
    /// # Errors
    /// [`XmlError::Content`] naming the element.
    pub fn refuse_repeat(&self, held: bool, owner: &str) -> Result<(), XmlError> {
        if held && self.from_sender {
            return Err(self.refuse_open(format!("occurs again in {owner}, which holds one")));
        }
        Ok(())
    }

    /// Refuses the entry just read when it gives a key of `owner` a value that
    /// `differs` from the one it holds, in a sender's document.
    ///
    /// # Errors
    /// [`XmlError::Content`] naming the element, and never the value.
    pub fn refuse_second_value(&self, differs: bool, owner: &str) -> Result<(), XmlError> {
        if differs && self.from_sender {
            return Err(self.invalid_content(format!("gives a key of {owner} a second value")));
        }
        Ok(())
    }

    /// The refusal of the element opened most recently and not yet closed.
    pub(super) fn refuse_open(&self, detail: String) -> XmlError {
        XmlError::Content {
            location: Box::new(self.located_open()),
            detail,
        }
    }

    /// Consume the rest of the current element's subtree (its start already read).
    ///
    /// # Errors
    /// Propagates parse errors; errors on premature EOF.
    pub fn skip_element(&mut self) -> Result<(), XmlError> {
        let mut depth = 1i32;
        while depth > 0 {
            match self.read()? {
                XmlEvent::Start(_) => depth += 1,
                XmlEvent::End => depth -= 1,
                XmlEvent::Eof => return Err(XmlError::Parse("unexpected EOF in element".into())),
                XmlEvent::Text(_) => {}
            }
        }
        Ok(())
    }
}
