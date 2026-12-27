// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Every refusal of a posted form at once.
//!
//! The checks of a form stop at the first value they refuse. A person who has
//! to correct a form needs them all, so the refused fields are put back and
//! the rest is tried again: each refusal comes from the check that decides
//! about the save. No specification governs this: our own design.

use std::collections::{BTreeMap, BTreeSet};

use crate::cdr::compose::FlatDocument;
use crate::preferences::Locale;
use crate::views::form::number::text_read;
use crate::views::form::refusal::{Refusal, Unwritten};
use crate::views::form::{Field, Form, Input, given};

/// The posted text of each input, by its FLAT key.
type Values = BTreeMap<String, Option<String>>;

/// What the inputs of a form hold before a person changes them, and the
/// language they are typed in.
pub(crate) struct Before {
    /// The text of each input, by its FLAT key.
    pub(crate) values: Values,
    /// The language of the numbers.
    pub(crate) locale: Locale,
}

impl Before {
    /// Why the text `values` have for `input` is none of its values, `None`
    /// for one it takes and for a blank one.
    fn misread(&self, input: &Input, values: &Values) -> Option<Refusal> {
        let text = given(values.get(&input.key))?;
        text_read(input, text, self.locale)
            .and_then(|text| input.value(&text))
            .err()
    }

    /// Whether `values` say of `field` what it held before.
    fn is_kept(&self, field: &Field, values: &Values) -> bool {
        field
            .all_inputs()
            .all(|input| given(values.get(&input.key)) == given(self.values.get(&input.key)))
    }

    /// Puts `field` back in `values`, with the fields of the other kinds of
    /// value of its element, since a change moves the value from one to the
    /// other.
    fn put_back(&self, field: &Field, form: &Form, values: &mut Values) {
        let of_the_element = form
            .fields()
            .filter(|other| other.key == field.key || field.other_kinds.contains(&other.key));
        for input in of_the_element.flat_map(Field::all_inputs) {
            match self.values.get(&input.key) {
                Some(text) => values.insert(input.key.clone(), text.clone()),
                None => values.remove(&input.key),
            };
        }
    }
}

impl Form {
    /// [`Self::document`], with every refusal of `values` in place of the first.
    ///
    /// # Errors
    /// Returns [`Unwritten::Unknown`] alone for a key that is no input of the
    /// form, else an [`Unwritten::Value`] for each value refused.
    pub fn document_or_refusals(
        &self,
        values: &Values,
        context: &FlatDocument,
        locale: Locale,
    ) -> Result<FlatDocument, Vec<Unwritten>> {
        let blank = Before {
            values: Values::new(),
            locale,
        };
        let document = |values: &Values| self.document(values, context.clone(), locale);
        self.each_refusal(values, &blank, document, Unwritten::key)
    }

    /// What `save` makes of the posted `values`, or each refusal of a field that
    /// `before` does not hold as it is. A refusal that names no field by `key`
    /// is told only when it is the first.
    pub(crate) fn each_refusal<T, E: From<Unwritten>>(
        &self,
        values: &Values,
        before: &Before,
        save: impl Fn(&Values) -> Result<T, E>,
        key: impl Fn(&E) -> Option<&str>,
    ) -> Result<T, Vec<E>> {
        let field_of = |refusal: &E| {
            let key = key(refusal)?;
            let is_named =
                |field: &&Field| field.key == key || field.all_inputs().any(|own| own.key == key);
            self.fields().find(is_named)
        };
        let first = match save(values) {
            Ok(saved) => return Ok(saved),
            Err(first) if field_of(&first).is_none() => return Err(vec![first]),
            Err(first) => first,
        };
        let mut rest = values.clone();
        let mut refused: Vec<E> = Vec::new();
        let mut done: BTreeSet<&str> = BTreeSet::new();
        for field in self.fields() {
            if field.locked.is_some() || before.is_kept(field, values) {
                continue;
            }
            for input in field.all_inputs() {
                if let Some(refusal) = before.misread(input, values) {
                    let key = input.key.clone();
                    refused.push(Unwritten::Value { key, refusal }.into());
                    done.insert(&field.key);
                }
            }
            if done.contains(field.key.as_str()) {
                before.put_back(field, self, &mut rest);
            }
        }
        // A text that is no value of its input is refused first, so without one this is the first.
        let mut next = if refused.is_empty() {
            Some(first)
        } else {
            save(&rest).err()
        };
        while let Some(refusal) = next {
            let Some(field) = field_of(&refusal) else {
                break;
            };
            if !done.insert(&field.key) {
                break;
            }
            before.put_back(field, self, &mut rest);
            refused.push(refusal);
            next = save(&rest).err();
        }
        Err(refused)
    }
}
