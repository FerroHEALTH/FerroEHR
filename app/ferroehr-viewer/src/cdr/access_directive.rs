// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One new directive of a record's `EHR_ACCESS`, and the choices a form
//! offers for the data it covers.
//!
//! A directive covers the whole record, single documents of it or kinds of
//! document, of a category of data or of a sensitivity, each optionally narrowed to when they were stored, and names
//! everyone its kind binds or single parties. It carries whom it leaves out
//! as an exception inside it, because a deny decides over any permit beside
//! it (draft access control, The Decision Procedure). Every part names
//! something the CDR decides on; there is no free text a directive could
//! rest on without covering anything.

use std::collections::{BTreeMap, BTreeSet};

use jiff::civil::Date;
use jiff::tz::TimeZone;
use openehr_base::containers::NonEmptyVec;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::object_ref::{ObjectRef, ObjectRefData};
use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_base::v1_3::base_types::identification::terminology_id::TerminologyId;
use openehr_rm::draft::access_control::access_control::access_actor_scope::AccessActorScope;
use openehr_rm::draft::access_control::access_control::access_data_scope::AccessDataScope;
use openehr_rm::draft::access_control::access_control::access_directive::AccessDirective;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date_time::DvDateTime;
use openehr_rm::v1_2::data_types::quantity::dv_interval::DvInterval;
use openehr_rm::v1_2::data_types::text::code_phrase::CodePhrase;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use openehr_rm::v1_2::data_types::text::dv_text::{DvText, DvTextData};
use uuid::Uuid;

use crate::cdr::access_coverage::DataCode;
use crate::cdr::care_write::DEMOGRAPHIC;
use crate::cdr::compositions::TEMPLATES;
use crate::cdr::parties::PartyKind;
use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Credential};

/// The terminology of the draft access control package's own codes.
const ACCESS: &str = "openehr_access";
/// The terminology of a directive's effect.
const PROVISION: &str = "HL7_ConsentProvisionType";

/// What a directive instructs (`ACCESS_DIRECTIVE.kind`, the kinds of a
/// directive of an EHR).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A consent, which permits or denies; a caller it denies is told so.
    Consent,
    /// A restriction (EHDS Art. 8): what it covers reads as absent.
    Restriction,
    /// An opt-out from the access services (EHDS Art. 10).
    OptOut,
    /// The scope of a representation.
    Delegation,
}

impl Kind {
    /// The kind of `code`, `None` for any other code.
    #[must_use]
    pub fn of(code: &str) -> Option<Self> {
        match code {
            "consent" => Some(Self::Consent),
            "restriction" => Some(Self::Restriction),
            "opt_out" => Some(Self::OptOut),
            "delegation" => Some(Self::Delegation),
            _ => None,
        }
    }

    /// Its code.
    const fn code(self) -> &'static str {
        match self {
            Self::Consent => "consent",
            Self::Restriction => "restriction",
            Self::OptOut => "opt_out",
            Self::Delegation => "delegation",
        }
    }
}

/// The data a directive covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Covers {
    /// The whole record, later documents included.
    Record,
    /// Single documents, by their versioned object.
    Documents(BTreeSet<Uuid>),
    /// Every document of these templates, later ones included.
    Kinds(BTreeSet<String>),
    /// Every document of these categories of data, later ones included.
    Categories(Vec<Term>),
    /// Every document of these sensitivities, later ones included.
    Sensitivities(Vec<Term>),
}

/// A code a data scope names, with its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    /// The code.
    pub code: DataCode,
    /// Its text.
    pub text: String,
}

impl Term {
    /// The `DV_CODED_TEXT` this is.
    fn coded(&self) -> DvCodedText {
        DvCodedText {
            value: self.text.clone(),
            ..coded(&self.code.code, &self.code.system)
        }
    }
}

/// A party a directive names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Named {
    /// Its versioned object at the CDR.
    pub uid: Uuid,
    /// Its class.
    pub kind: PartyKind,
}

/// The days from the first to the last, both included and each open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Days {
    /// The first day.
    pub from: Option<Date>,
    /// The last day.
    pub until: Option<Date>,
}

/// Why a directive cannot be written, by the code its message has on the
/// form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Unwritable {
    /// A restriction or an opt-out that permits.
    #[error("effect")]
    Effect,
    /// A period that ends before it starts.
    #[error("period")]
    Period,
    /// Nothing is chosen that the directive covers.
    #[error("covers")]
    Covers,
    /// An opt-out that names data or a party: it covers the whole record and
    /// binds the access services.
    #[error("optOut")]
    OptOut,
    /// An exception to a directive that permits.
    #[error("except")]
    Except,
    /// A party both named and left out.
    #[error("both")]
    Both,
    /// A `ROLE`, which is no caller.
    #[error("party")]
    Party,
}

/// A directive the form adds.
#[derive(Clone)]
pub struct NewDirective<'a> {
    /// Its name.
    pub name: &'a str,
    /// The archetype node it stands at.
    pub node: &'a str,
    /// What it instructs.
    pub kind: Kind,
    /// Whether it denies.
    pub denies: bool,
    /// The data it covers.
    pub covers: Covers,
    /// When the data it covers were stored.
    pub stored: Days,
    /// The parties it names; none names everyone its kind binds.
    pub names: BTreeSet<Named>,
    /// The parties a directive that denies leaves out.
    pub except: BTreeSet<Named>,
    /// When it is in force.
    pub force: Days,
    /// `emergency_override`.
    pub emergency: bool,
}

impl std::fmt::Debug for NewDirective<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewDirective")
            .field("kind", &self.kind)
            .field("denies", &self.denies)
            .finish_non_exhaustive()
    }
}

impl NewDirective<'_> {
    /// The `ACCESS_DIRECTIVE` this is, its days read in `zone`.
    ///
    /// # Errors
    /// Returns [`Unwritable`] for a directive the package's invariants
    /// refuse, or one that would cover or leave out nothing.
    pub fn directive(&self, zone: &TimeZone) -> Result<AccessDirective, Unwritable> {
        if matches!(self.kind, Kind::Restriction | Kind::OptOut) && !self.denies {
            return Err(Unwritable::Effect);
        }
        if !self.except.is_empty() && !self.denies {
            return Err(Unwritable::Except);
        }
        if !self.names.is_disjoint(&self.except) {
            return Err(Unwritable::Both);
        }
        if self.kind == Kind::OptOut
            && (self.covers != Covers::Record
                || self.stored != Days::default()
                || !self.names.is_empty()
                || !self.except.is_empty())
        {
            return Err(Unwritable::OptOut);
        }
        let relationship = (self.kind == Kind::Delegation).then_some("representative");
        let exceptions = match actors(&self.except, None)? {
            None => None,
            some => NonEmptyVec::new(vec![AccessDirective {
                applies_to: some,
                ..bare(self.name, self.node, Kind::Consent, false)
            }])
            .ok(),
        };
        Ok(AccessDirective {
            applies_to: actors(&self.names, relationship)?,
            data: self.data(zone)?,
            time_validity: period(self.force, zone)?,
            emergency_override: self.emergency,
            exceptions,
            ..bare(self.name, self.node, self.kind, self.denies)
        })
    }

    /// The data scope, `None` for the whole record.
    fn data(&self, zone: &TimeZone) -> Result<Option<NonEmptyVec<AccessDataScope>>, Unwritable> {
        let recorded = period(self.stored, zone)?;
        if self.covers == Covers::Record && recorded.is_none() {
            return Ok(None);
        }
        let scope = AccessDataScope {
            recorded,
            ..self.covers.scope()?
        };
        Ok(NonEmptyVec::new(vec![scope]).ok())
    }
}

impl Covers {
    /// The data scope that covers this, whenever the data were stored; one
    /// for the whole record names nothing.
    ///
    /// # Errors
    /// Returns [`Unwritable::Covers`] when nothing is chosen.
    pub fn scope(&self) -> Result<AccessDataScope, Unwritable> {
        let mut scope = AccessDataScope {
            objects: None,
            templates: None,
            archetypes: None,
            categories: None,
            sensitivities: None,
            confidentialities: None,
            origins: None,
            episodes: None,
            recorded: None,
        };
        match self {
            Self::Record => {}
            Self::Documents(uids) => {
                scope.objects = Some(chosen(uids.iter().copied().map(document))?)
            }
            Self::Kinds(templates) => scope.templates = Some(chosen(templates.iter().cloned())?),
            Self::Categories(terms) => {
                scope.categories = Some(chosen(terms.iter().map(Term::coded))?)
            }
            Self::Sensitivities(terms) => {
                scope.sensitivities = Some(chosen(terms.iter().map(Term::coded))?);
            }
        }
        Ok(scope)
    }
}

/// The choices of `items`, at least one.
fn chosen<T>(items: impl Iterator<Item = T>) -> Result<NonEmptyVec<T>, Unwritable> {
    NonEmptyVec::new(items.collect()).map_err(|_empty| Unwritable::Covers)
}

/// The reference to the versioned composition `uid` of the record.
fn document(uid: Uuid) -> ObjectRef {
    ObjectRef::ObjectRef(ObjectRefData {
        namespace: String::from("local"),
        r#type: String::from("VERSIONED_COMPOSITION"),
        id: ObjectId::HierObjectId(HierObjectId::from(uid)),
    })
}

/// One actor scope per party of `parties`, each holding `relationship`;
/// `None` when there are none.
fn actors(
    parties: &BTreeSet<Named>,
    relationship: Option<&str>,
) -> Result<Option<NonEmptyVec<AccessActorScope>>, Unwritable> {
    if parties.iter().any(|party| party.kind == PartyKind::Role) {
        return Err(Unwritable::Party);
    }
    let scopes = parties
        .iter()
        .map(|party| AccessActorScope {
            party: Some(PartyRef {
                namespace: DEMOGRAPHIC.to_owned(),
                r#type: party.kind.class().to_owned(),
                id: ObjectId::HierObjectId(HierObjectId::from(party.uid)),
            }),
            role: None,
            relationship: relationship.map(|code| coded(code, ACCESS)),
            care_roles: None,
            care_path: None,
            organisation_type: None,
            caller_kind: None,
        })
        .collect();
    // NOTE: no party is a legitimate answer: the directive then names everyone its kind binds.
    Ok(NonEmptyVec::new(scopes).ok())
}

/// A directive of `kind` with nothing but its name and effect.
fn bare(name: &str, node: &str, kind: Kind, denies: bool) -> AccessDirective {
    AccessDirective {
        name: text(name),
        archetype_node_id: node.to_owned(),
        uid: None,
        links: None,
        archetype_details: None,
        feeder_audit: None,
        kind: coded(kind.code(), ACCESS),
        effect: coded(if denies { "deny" } else { "permit" }, PROVISION),
        applies_to: None,
        operations: None,
        purposes: None,
        data: None,
        time_validity: None,
        emergency_override: false,
        exceptions: None,
        instructed_by: None,
        instructed: None,
        legal_grounds: None,
        evidence: None,
        identifiers: None,
        details: None,
    }
}

/// A `DV_TEXT` of `value`.
#[must_use]
pub fn text(value: &str) -> DvText {
    DvText::DvText(DvTextData {
        value: value.to_owned(),
        hyperlink: None,
        formatting: None,
        mappings: None,
        language: None,
        encoding: None,
    })
}

/// A `DV_CODED_TEXT` of `code` in `terminology`, its text the code.
fn coded(code: &str, terminology: &str) -> DvCodedText {
    DvCodedText {
        value: code.to_owned(),
        hyperlink: None,
        formatting: None,
        mappings: None,
        language: None,
        encoding: None,
        defining_code: CodePhrase {
            terminology_id: TerminologyId {
                value: terminology.to_owned(),
            },
            code_string: code.to_owned(),
            preferred_term: None,
        },
    }
}

/// The `DV_INTERVAL<DV_DATE_TIME>` from the start of the first of `days` to
/// the end of the last in `zone`, open where a day is not given; `None` when
/// neither is.
fn period(days: Days, zone: &TimeZone) -> Result<Option<DvInterval<DvDateTime>>, Unwritable> {
    let Days { from, until } = days;
    if from.is_none() && until.is_none() {
        return Ok(None);
    }
    if let (Some(from), Some(until)) = (from, until)
        && until < from
    {
        return Err(Unwritable::Period);
    }
    let start = |day: Date| {
        zone.to_timestamp(day.at(0, 0, 0, 0))
            .map(|start| DvDateTime {
                normal_status: None,
                normal_range: None,
                other_reference_ranges: None,
                magnitude_status: None,
                accuracy: None,
                value: start.to_string(),
            })
            .map_err(|_unplaced| Unwritable::Period)
    };
    let lower = from.map(start).transpose()?;
    let upper = until
        .map(|day| {
            day.tomorrow()
                .map_err(|_beyond| Unwritable::Period)
                .and_then(start)
        })
        .transpose()?;
    Ok(Some(DvInterval {
        lower_unbounded: lower.is_none(),
        upper_unbounded: upper.is_none(),
        lower_included: lower.is_some(),
        upper_included: false,
        lower,
        upper,
    }))
}

/// The record's compositions of the template `$template`.
const OF_KIND: &str = "SELECT COUNT(c/uid/value) FROM EHR e CONTAINS COMPOSITION c \
     WHERE e/ehr_id/value = $ehr_id AND c/archetype_details/template_id/value = $template";

impl Cdr {
    /// Counts the record's compositions of each template it holds any of,
    /// as far as the user may read them.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a result set is not the one asked
    /// for, and the errors of the calls.
    pub async fn record_kinds(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<BTreeMap<String, u64>, CdrError> {
        let none = BTreeMap::<&str, String>::new();
        let held = self
            .query(credential, Scope::Record(ehr_id), TEMPLATES, &none)
            .await?;
        // NOTE: a composition committed against no template is of no kind a directive can name.
        let templates = held
            .rows
            .iter()
            .filter_map(|row| row.first())
            .filter(|cell| !cell.is_null())
            .map(|cell| cell.as_str().map(str::to_owned).ok_or(CdrError::Shape))
            .collect::<Result<Vec<String>, CdrError>>()?;
        let counts = templates.into_iter().map(|template| async move {
            let named = BTreeMap::from([("template", template.clone())]);
            self.count(credential, Scope::Record(ehr_id), OF_KIND, &named)
                .await
                .map(|count| (template, count))
        });
        futures::future::try_join_all(counts)
            .await
            .map(BTreeMap::from_iter)
    }
}

#[cfg(test)]
mod tests {
    use openehr_query::parser::parse_str;
    use openehr_rm::draft::access_control::access_control::access_directive::AccessDirective;

    use super::*;

    const GP: Named = Named {
        uid: Uuid::from_u128(0x4a1c_7e52_0b3d_4f6a_9c2e_1d8b_5a7f_3e01),
        kind: PartyKind::Person,
    };

    fn hidden(covers: Covers) -> NewDirective<'static> {
        NewDirective {
            name: "Hidden",
            node: "at0001",
            kind: Kind::Restriction,
            denies: true,
            covers,
            stored: Days::default(),
            names: BTreeSet::new(),
            except: BTreeSet::new(),
            force: Days::default(),
            emergency: true,
        }
    }

    fn day(text: &str) -> Option<Date> {
        Some(text.parse().expect("a day"))
    }

    /// The directive `new` writes, read back from its canonical JSON.
    fn round_trip(new: &NewDirective<'_>) -> AccessDirective {
        let written = new.directive(&TimeZone::UTC).expect("it is writable");
        let read: AccessDirective =
            openehr_its::json::from_canonical_json(&openehr_its::json::to_canonical_json(&written))
                .expect("it reads back");
        assert_eq!(written, read);
        read
    }

    #[test]
    fn a_restriction_of_one_kind_except_for_a_party_reads_back_as_written() {
        let mut new = hidden(Covers::Kinds(BTreeSet::from([String::from("notes.v1")])));
        new.except = BTreeSet::from([GP]);
        let read = round_trip(&new);
        let scopes = read.data.expect("a data scope").into_vec();
        assert_eq!(1, scopes.len());
        assert_eq!(
            Some(vec![String::from("notes.v1")]),
            scopes[0].templates.clone().map(NonEmptyVec::into_vec)
        );
        assert!(read.applies_to.is_none(), "it binds everyone");
        let except = read.exceptions.expect("an exception").into_vec();
        assert_eq!("permit", except[0].effect.defining_code.code_string);
        let actors = except[0].applies_to.clone().expect("a party").into_vec();
        assert_eq!("PERSON", actors[0].party.as_ref().expect("a party").r#type);
    }

    #[test]
    fn documents_and_a_storage_period_are_one_scope() {
        let mut new = hidden(Covers::Documents(BTreeSet::from([Uuid::from_u128(7)])));
        new.stored = Days {
            from: day("2026-12-01"),
            until: day("2026-12-31"),
        };
        let scopes = round_trip(&new).data.expect("a data scope").into_vec();
        assert_eq!(1, scopes.len());
        assert!(scopes[0].objects.is_some());
        let recorded = scopes[0].recorded.as_ref().expect("a period");
        assert_eq!(
            Some("2027-01-01T00:00:00Z"),
            recorded.upper.as_ref().map(|at| at.value.as_str()),
            "the last day is inside"
        );
    }

    #[test]
    fn a_category_and_a_sensitivity_carry_their_code_system_and_text() {
        let term = |system: &str, code: &str, text: &str| Term {
            code: DataCode {
                system: system.to_owned(),
                code: code.to_owned(),
            },
            text: text.to_owned(),
        };
        let written = |covers| {
            let scopes = round_trip(&hidden(covers))
                .data
                .expect("a data scope")
                .into_vec();
            assert_eq!(1, scopes.len());
            scopes[0].clone()
        };
        let category = written(Covers::Categories(vec![term(
            "urn:example:categories",
            "Laboratory-Reports",
            "Laboratory-Reports",
        )]));
        let named = category.categories.expect("a category").into_vec();
        assert_eq!("Laboratory-Reports", named[0].defining_code.code_string);
        assert_eq!(
            "urn:example:categories",
            named[0].defining_code.terminology_id.value
        );
        assert!(category.sensitivities.is_none());
        let sensitivity = written(Covers::Sensitivities(vec![term(
            "HL7_Confidentiality",
            "V",
            "Mental health",
        )]));
        let named = sensitivity.sensitivities.expect("a sensitivity").into_vec();
        assert_eq!("Mental health", named[0].value);
        assert_eq!("V", named[0].defining_code.code_string);
        assert!(sensitivity.categories.is_none());
    }

    #[test]
    fn the_whole_record_carries_no_scope() {
        assert!(round_trip(&hidden(Covers::Record)).data.is_none());
    }

    #[test]
    fn a_directive_that_would_cover_nothing_or_contradict_itself_is_refused() {
        let refused = |change: &dyn Fn(&mut NewDirective<'static>)| {
            let mut new = hidden(Covers::Record);
            change(&mut new);
            new.directive(&TimeZone::UTC).expect_err("it is refused")
        };
        assert_eq!(
            Unwritable::Covers,
            refused(&|new| new.covers = Covers::Documents(BTreeSet::new()))
        );
        assert_eq!(
            Unwritable::Covers,
            refused(&|new| new.covers = Covers::Kinds(BTreeSet::new()))
        );
        assert_eq!(
            Unwritable::Covers,
            refused(&|new| new.covers = Covers::Categories(Vec::new()))
        );
        assert_eq!(Unwritable::Effect, refused(&|new| new.denies = false));
        assert_eq!(
            Unwritable::Both,
            refused(&|new| {
                new.names = BTreeSet::from([GP]);
                new.except = BTreeSet::from([GP]);
            })
        );
        assert_eq!(
            Unwritable::Except,
            refused(&|new| {
                new.kind = Kind::Consent;
                new.denies = false;
                new.except = BTreeSet::from([GP]);
            })
        );
        assert_eq!(
            Unwritable::OptOut,
            refused(&|new| {
                new.kind = Kind::OptOut;
                new.names = BTreeSet::from([GP]);
            })
        );
        assert_eq!(
            Unwritable::Party,
            refused(&|new| {
                new.names = BTreeSet::from([Named {
                    kind: PartyKind::Role,
                    ..GP
                }]);
            })
        );
    }

    #[test]
    fn the_queries_are_aql_the_cdr_reads() {
        for aql in [TEMPLATES, OF_KIND] {
            assert!(parse_str(aql).is_ok(), "{aql}");
        }
    }
}
