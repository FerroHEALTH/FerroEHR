// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A stored composition opened in the form of its template, and the next
//! version a changed form gives.
//!
//! The form reads and writes FLAT, which carries less than a composition
//! holds: a renamed node, a hyperlink or the time of a participation has no
//! FLAT key. So the next version is the stored composition with the changed
//! fields put into it ([`Stored`]), never the document the form writes. What
//! the form cannot carry it does not change: such a field is locked, and it
//! names its value.
//!
//! A changed value is replaced whole. What the version said of the old one,
//! such as its `normal_status`, goes with it, and the field lists that. The
//! one exception is a stored `magnitude_status`, which the field shows as an
//! input of its own, since `<` 5 is another result than 5.
//!
//! No specification governs how a client edits a composition: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a stored value is read by the RM attribute the form names, from canonical JSON of any class"
)]

mod keyed;
mod keys;
mod places;
mod roots;

use std::collections::{BTreeMap, BTreeSet};

use openehr_its::json::to_canonical_value;
use openehr_rm::prelude::Composition;
use openehr_sdt::flat::convert::{rm_from_flat, rm_to_flat};
use openehr_sdt::flat::error::FlatError;
use openehr_sdt::flat::form::form_fields;
use openehr_sdt::flat::webtemplate::model::{WebTemplate, WebTemplateNode};
use openehr_sdt::rm_instance::{ValidationKind, validate_composition_typed};
use serde_json::{Map, Value};

use crate::cdr::carried::{CarryError, Stored};
use crate::cdr::compose::{FlatDocument, FlatValue};
use crate::preferences::Locale;
use crate::views::edited::keyed::keyed;
use crate::views::edited::keys::{
    element_of, given_text, is_data, is_of_the_element, says_why_null, stays_with, uid_key,
};
use crate::views::edited::places::Places;
use crate::views::form::kinds::{below, taken};
use crate::views::form::number::{all_read, all_shown};
use crate::views::form::refusal::{Refusal, Unwritten};
use crate::views::form::refused::Before;
use crate::views::form::{Field, Form, given, text_of};

/// Why a composition does not open in the form of its template.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Unopened {
    /// Its FLAT document does not read back as a composition.
    #[error("the FLAT document of the composition does not read back")]
    Flat(#[source] FlatError),
    /// Its FLAT document holds a value of no FLAT kind.
    #[error("the composition writes a FLAT value of no known kind")]
    Value(#[source] serde_json::Error),
    /// Its FLAT document leaves out a node the composition holds, or holds one
    /// twice, so the form would not show what is stored.
    #[error("the FLAT document does not hold each node of the composition once")]
    Nodes,
    /// It takes no marks.
    #[error("the composition does not open for a change")]
    Marks(#[source] CarryError),
}

impl Unopened {
    /// Which way the composition does not open, for a log line that holds no
    /// value of it.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Flat(_) => "flat",
            Self::Value(_) => "value",
            Self::Nodes => "nodes",
            Self::Marks(_) => "marks",
        }
    }
}

/// Why a changed form gives no next version.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Unsaved {
    /// A posted value is no value of the form.
    #[error("the form gives no document: {0:?}")]
    Form(Unwritten),
    /// The changed document is no composition of the template.
    #[error("the changed form gives no composition")]
    Flat(#[source] FlatError),
    /// A change has no certain place in the stored composition.
    #[error("the change does not go into the stored composition")]
    Carry {
        /// The key of the input whose change it is, `None` when each
        /// change alone has a place.
        key: Option<String>,
        /// Why.
        #[source]
        source: CarryError,
    },
}

impl Unsaved {
    /// The key of the input or the field it is a refusal of, `None` when it
    /// names none of the form.
    fn key(&self) -> Option<&str> {
        match self {
            Self::Form(unwritten) => unwritten.key(),
            Self::Carry { key, .. } => key.as_deref(),
            Self::Flat(_) => None,
        }
    }
}

impl From<Unwritten> for Unsaved {
    fn from(unwritten: Unwritten) -> Self {
        Self::Form(unwritten)
    }
}

/// A stored composition with the form it is edited in.
pub struct EditedComposition {
    stored: Stored<Composition>,
    /// The FLAT document of the marked copy.
    document: FlatDocument,
    /// What the form writes of the marked copy untouched.
    shown: Composition,
    /// The time the document's defaults take, the same for both writings.
    now: String,
    form: Form,
    /// The language the numbers are written in.
    locale: Locale,
    /// Whether the next version is a draft.
    is_draft: bool,
}

impl std::fmt::Debug for EditedComposition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditedComposition")
            .field("template", &self.form.template)
            .finish_non_exhaustive()
    }
}

impl EditedComposition {
    /// `composition` opened in the form of its template `wt`, its numbers
    /// shown and read as `locale` writes them.
    ///
    /// # Errors
    /// Returns [`Unopened`] for a composition whose FLAT document the form
    /// cannot read or does not give a composition again.
    pub fn open(
        composition: &Composition,
        wt: &WebTemplate,
        now: &str,
        locale: Locale,
    ) -> Result<Self, Unopened> {
        let stored = Stored::of(composition).map_err(Unopened::Marks)?;
        let read = keyed(stored.marked()).map_err(Unopened::Marks)?;
        let flat = rm_to_flat(&read, wt).map_err(|refusal| match refusal {
            FlatError::ContentWithoutPath { .. } => Unopened::Nodes,
            other => Unopened::Flat(other),
        })?;
        let shown = rm_from_flat(&flat, wt, now).map_err(Unopened::Flat)?;
        let document: FlatDocument =
            serde_json::from_value(Value::Object(flat)).map_err(Unopened::Value)?;
        let places = Places::of(&stored, &document, &wt.tree.id, locale);
        if !places.each_once(&to_canonical_value(&shown)) {
            return Err(Unopened::Nodes);
        }
        let nodes: BTreeMap<String, &WebTemplateNode> = form_fields(wt)
            .into_iter()
            .map(|field| (field.key, field.node))
            .collect();
        let mut form = Form::of(wt);
        for field in form.groups.iter_mut().flat_map(|group| &mut group.fields) {
            places.describe(field, nodes.get(&field.key).copied());
        }
        let more = places.more(&form.groups);
        for (group, more) in form.groups.iter_mut().zip(more) {
            group.more = more;
        }
        Ok(Self {
            stored,
            document,
            shown,
            now: now.to_owned(),
            form,
            locale,
            is_draft: false,
        })
    }

    /// The composition edited into a draft, which may leave out what the
    /// template asks.
    ///
    /// NOTE: RM 1.2.0 common, "Incomplete Content": an incomplete version respects its template "with
    /// all existence and cardinality lower limits set to zero".
    #[must_use]
    pub fn with_draft(mut self, is_draft: bool) -> Self {
        self.is_draft = is_draft;
        self
    }

    /// The form, each field with what the stored value brings: its status,
    /// what goes with a change, and whether the form changes it at all.
    #[must_use]
    pub fn form(&self) -> &Form {
        &self.form
    }

    /// The text each input holds in the version, by its FLAT key; a locked
    /// field fills none.
    #[must_use]
    pub fn filled(&self) -> BTreeMap<String, String> {
        all_shown(&self.form, self.held(), self.locale)
    }

    /// [`Self::filled`] with each number in the notation of JSON.
    fn held(&self) -> BTreeMap<String, String> {
        self.form
            .fields()
            .filter(|field| field.locked.is_none())
            .flat_map(|field| {
                field.all_inputs().filter_map(|input| {
                    Some((input.key.clone(), field.held(input, &self.document)?))
                })
            })
            .collect()
    }

    /// The next version of the composition: the stored one with the fields
    /// the posted `values` change.
    ///
    /// Unchanged values give the stored composition. A version that is no draft
    /// states the archetype of each entry.
    ///
    /// # Errors
    /// Returns [`Unsaved::Form`] for a key that is no input of the form, a
    /// value its input refuses and a value for a locked field,
    /// [`Unsaved::Flat`] when the values give no composition of the template,
    /// and [`Unsaved::Carry`] for a change with no certain place in the
    /// stored composition.
    pub fn next(
        &self,
        values: &BTreeMap<String, Option<String>>,
        wt: &WebTemplate,
    ) -> Result<Composition, Unsaved> {
        let values = &all_read(&self.form, values, self.locale).map_err(Unsaved::Form)?;
        let carried = self.carry(values, wt)?;
        if !self.is_draft
            && let Ok(next) = &carried
            && let Some(field) = self.missed(next, values, wt)
        {
            return Err(Unsaved::Form(Unwritten::whole(field, Refusal::Required)));
        }
        let next = carried.map_err(|source| {
            let refused_alone = |field: &&Field| {
                let mut alone = self.untouched();
                for input in field.all_inputs() {
                    alone.insert(input.key.clone(), values.get(&input.key).cloned().flatten());
                }
                matches!(self.carry(&alone, wt), Ok(Err(_)))
            };
            let filled = self.held();
            let key = self
                .form
                .fields()
                .filter(|field| !is_unchanged(field, values, &filled))
                .find(refused_alone)
                .map(|field| field.first_key().to_owned());
            Unsaved::Carry { key, source }
        })?;
        if self.is_draft {
            return Ok(next);
        }
        roots::stated(next).map_err(|source| Unsaved::Carry {
            key: None,
            source: CarryError::Shape(source),
        })
    }

    /// [`Self::next`], with every refusal of `values` in place of the first.
    ///
    /// # Errors
    /// Returns an [`Unsaved`] for each field whose change is refused, or the one
    /// that names no field.
    pub fn next_or_refusals(
        &self,
        values: &BTreeMap<String, Option<String>>,
        wt: &WebTemplate,
    ) -> Result<Composition, Vec<Unsaved>> {
        let filled = self.filled().into_iter();
        let before = Before {
            values: filled.map(|(key, text)| (key, Some(text))).collect(),
            locale: self.locale,
        };
        let next = |values: &BTreeMap<_, _>| self.next(values, wt);
        self.form.each_refusal(values, &before, next, Unsaved::key)
    }

    /// The key of each stored value the template does not allow that the posted
    /// `values` leave as it is, for the refusal of a CDR that judges the whole
    /// composition.
    #[must_use]
    pub fn unlisted(&self, values: &BTreeMap<String, Option<String>>) -> Vec<&str> {
        let Ok(values) = all_read(&self.form, values, self.locale) else {
            return Vec::new();
        };
        let filled = self.held();
        self.form
            .fields()
            .filter(|field| is_unchanged(field, &values, &filled))
            .filter_map(|field| Some(field.unlisted.as_ref()?.key.as_str()))
            .collect()
    }

    /// The cleared field whose value the template misses in `next`: one in a
    /// group that keeps something else, or in a group the template requires.
    /// A value the stored composition already lacks is no fault of a change.
    ///
    /// NOTE: the CDR refuses such a version by the same check, AM 1.4 `C_OBJECT.occurrences`, and
    /// names an RM path; the form names the field.
    fn missed(
        &self,
        next: &Composition,
        values: &BTreeMap<String, Option<String>>,
        wt: &WebTemplate,
    ) -> Option<&Field> {
        let filled = self.held();
        let is_cleared = |field: &&Field| {
            let in_group = field.clearing.as_ref();
            in_group.is_some_and(|clearing| !clearing.clusters.is_empty())
                && field
                    .inputs
                    .iter()
                    .all(|input| given(values.get(&input.key)).is_none())
        };
        let cleared: Vec<&Field> = self.form.fields().filter(is_cleared).collect();
        let first = cleared.first()?;
        let missing = missing(next, wt);
        let stored = self.carry(&self.untouched(), wt);
        if matches!(stored, Ok(Ok(stored)) if self::missing(&stored, wt) >= missing) {
            return None;
        }
        let kept = |field: &&&Field| {
            let mut kept = values.clone();
            for input in field.all_inputs() {
                kept.insert(input.key.clone(), filled.get(&input.key).cloned());
            }
            let without = self.carry(&kept, wt);
            matches!(without, Ok(Ok(next)) if self::missing(&next, wt) < missing)
        };
        cleared.iter().find(kept).or(Some(first)).copied()
    }

    /// The values the form posts when nobody touched it.
    fn untouched(&self) -> BTreeMap<String, Option<String>> {
        self.held()
            .into_iter()
            .map(|(key, text)| (key, Some(text)))
            .collect()
    }

    /// The stored composition with the changes of `values` carried into it.
    fn carry(
        &self,
        values: &BTreeMap<String, Option<String>>,
        wt: &WebTemplate,
    ) -> Result<Result<Composition, CarryError>, Unsaved> {
        let amended = self.amended(values).map_err(Unsaved::Form)?;
        let flat: Map<String, Value> = amended
            .document
            .into_iter()
            .map(|(key, value)| (key, json_of(value)))
            .collect();
        let wanted = rm_from_flat(&flat, wt, &self.now).map_err(|refusal| self.unread(refusal))?;
        // A reader leaves out a value it cannot build, which is no way to refuse one.
        let read = rm_to_flat(&wanted, wt).map_err(Unsaved::Flat)?;
        let holds = |field: &String| {
            read.keys()
                .any(|key| below(key, field).is_some_and(is_data))
        };
        if let Some(key) = amended.written.into_iter().find(|field| !holds(field)) {
            return Err(Unsaved::Form(Unwritten::Value {
                key,
                refusal: Refusal::Locked,
            }));
        }
        Ok(self.stored.next(&self.shown, &wanted, &amended.cleared))
    }

    /// Why the changed document reads as no composition: the field that asks for
    /// what it leaves out, where the form has one, such as the narrative of an
    /// instruction the change brings.
    fn unread(&self, refusal: FlatError) -> Unsaved {
        let asks = match &refusal {
            FlatError::MissingRequiredSuffix { key } => self
                .form
                .fields()
                .find(|field| below(key, &field.key).is_some()),
            _ => None,
        };
        asks.map_or_else(
            || Unsaved::Flat(refusal),
            |field| Unsaved::Form(Unwritten::whole(field, Refusal::Required)),
        )
    }

    /// The FLAT document with the changed fields of `values`. A cleared value
    /// that has an element of its own stays in it and leaves by its mark, so
    /// the document takes no node out.
    fn amended(&self, values: &BTreeMap<String, Option<String>>) -> Result<Amended, Unwritten> {
        self.form.knows(values)?;
        let filled = self.held();
        let (mut document, mut written) = (self.document.clone(), Vec::new());
        let mut emptied = Vec::new();
        for field in self.form.fields() {
            if is_unchanged(field, values, &filled) {
                continue;
            }
            if field.locked.is_some() {
                return Err(Unwritten::whole(field, Refusal::Locked));
            }
            if field
                .inputs
                .iter()
                .all(|input| given(values.get(&input.key)).is_none())
            {
                emptied.push(field);
                continue;
            }
            let units = format!("{}|units", field.key);
            let unit_kept = given(values.get(&units)) == given_text(filled.get(&units));
            let element = element_of(&field.key, &document);
            document.retain(|key, _| {
                if let Some(rest) = below(key, &field.key)
                    && !is_of_the_element(rest)
                {
                    return stays_with(field, rest, unit_kept);
                }
                // NOTE: RM `ELEMENT`, `Inv_null_flavour_indicated`: a value and a null flavour exclude each other.
                !element
                    .as_deref()
                    .is_some_and(|element| below(key, element).is_some_and(says_why_null))
            });
            field.write(values, &mut document)?;
            // NOTE: Simplified Formats `master05`, `DV_CODED_TEXT`: a text under `|other` has no
            // `|terminology`, so the one of the stored code goes with the code.
            let terminology = format!("{}|terminology", field.key);
            if document.contains_key(&format!("{}|other", field.key))
                && given(values.get(&terminology)).is_none()
            {
                document.remove(&terminology);
            }
            written.push(field.key.clone());
        }
        let is_given = |field: &Field| written.contains(&field.key);
        let has_value = |field: &Field| {
            is_given(field)
                || (holds(field, &filled) && !emptied.iter().any(|other| other.key == field.key))
        };
        if let Some(field) = taken(&self.form, is_given, has_value) {
            return Err(Unwritten::whole(field, Refusal::Taken));
        }
        let mut cleared = BTreeSet::new();
        for field in emptied {
            let element = element_of(&field.key, &document);
            let mark = element
                .as_deref()
                .and_then(|element| document.get(&uid_key(element)));
            // The element has a value of another type now, or the field is an attribute of its node.
            let replaced = element
                .is_some_and(|element| written.iter().any(|key| below(key, &element).is_some()));
            // The reference model asks an attribute of its object in a draft too.
            let is_asked = field.mandatory && !(self.is_draft && field.clearing.is_some());
            if is_asked && !replaced {
                return Err(Unwritten::whole(field, Refusal::Required));
            }
            match mark.filter(|_| !replaced) {
                Some(mark) => {
                    cleared.insert(text_of(mark));
                }
                None => {
                    document.retain(|key, _| below(key, &field.key).is_none_or(is_of_the_element));
                }
            }
        }
        Ok(Amended {
            document,
            written,
            cleared,
        })
    }
}

/// How many nodes the template `wt` requires that `composition` lacks.
fn missing(composition: &Composition, wt: &WebTemplate) -> usize {
    validate_composition_typed(composition, wt)
        .iter()
        .filter(|fault| fault.kind == ValidationKind::Required)
        .count()
}

/// Whether the version holds a value `field` shows: in an input, by `filled`,
/// the texts of them all, or as the text of a locked field.
fn holds(field: &Field, filled: &BTreeMap<String, String>) -> bool {
    let locked = field.locked.as_ref();
    locked.is_some_and(|locked| !locked.texts.is_empty())
        || field
            .inputs
            .iter()
            .any(|input| filled.contains_key(&input.key))
}

/// Whether the posted `values` say of `field` what `filled`, the form of the
/// version, says.
fn is_unchanged(
    field: &Field,
    values: &BTreeMap<String, Option<String>>,
    filled: &BTreeMap<String, String>,
) -> bool {
    field
        .all_inputs()
        .all(|input| given(values.get(&input.key)) == given_text(filled.get(&input.key)))
}

/// The JSON of a FLAT value.
fn json_of(value: FlatValue) -> Value {
    match value {
        FlatValue::Boolean(value) => value.into(),
        FlatValue::Integer(value) => value.into(),
        FlatValue::Decimal(value) => value.into(),
        FlatValue::Text(value) => value.into(),
        FlatValue::Raw(value) => value.into(),
    }
}

/// A FLAT document with the changes of a posted form.
struct Amended {
    document: FlatDocument,
    /// The keys of the fields that were given a value.
    written: Vec<String>,
    /// The marks of the elements the form cleared.
    cleared: BTreeSet<String>,
}
