// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `ACCESS_POLICY` a posted form makes of the version it was drawn from.
//!
//! A row that keeps a stored item carries it with the name and emergency
//! override the form posts; an added row becomes a new item at the archetype
//! node the stored ones have, or the node of the CDR's default archetype
//! `openEHR-EHR-ACCESS_POLICY.controller.v1`. No openEHR specification
//! governs the form: our own design over the draft access control package.

use std::collections::BTreeSet;

use laravel::validation::{Sometimes, invalid};
use openehr_base::containers::{NonEmptyVec, present_nonempty};
use openehr_base::v1_3::base_types::identification::archetype_id::ArchetypeId;
use openehr_rm::draft::access_control::access_control::access_actor_scope::AccessActorScope;
use openehr_rm::draft::access_control::access_control::access_classification::AccessClassification;
use openehr_rm::draft::access_control::access_control::access_data_scope::AccessDataScope;
use openehr_rm::draft::access_control::access_control::access_directive::AccessDirective;
use openehr_rm::draft::access_control::access_control::access_justification::AccessJustification;
use openehr_rm::draft::access_control::access_control::access_log_restriction::AccessLogRestriction;
use openehr_rm::draft::access_control::access_control::access_log_retention::AccessLogRetention;
use openehr_rm::draft::access_control::access_control::access_policy::AccessPolicy;
use openehr_rm::draft::access_control::terminology::log::AccessorKind;
use openehr_rm::draft::access_control::terminology::{
    CallerKind, Confidentiality, DirectiveKind, Effect, OperationClass, Term, Withheld, coded_text,
};
use openehr_rm::v1_2::data_types::basic::dv_identifier::DvIdentifier;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_duration::DvDuration;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use openehr_rm::v1_2::data_types::text::dv_text::{DvText, DvTextData};

use super::{
    ACT_REASON, ClassificationInput, DirectiveInput, JustificationInput, PURPOSES, PolicyInput,
    RestrictionInput, acceptable,
};

/// A posted row or value the policy cannot hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Unfit;

/// `current` with the members `input` posts; every other member stays.
///
/// # Errors
/// Fails validation with the member's name for a value the policy cannot
/// hold.
pub(super) fn edited(current: &AccessPolicy, input: &PolicyInput) -> laravel::Result<AccessPolicy> {
    let mut policy = current.clone();
    policy.care_relationship_required = input.care_required;
    policy.purpose_required = input.purpose_required;
    let Sometimes::Present(grace) = &input.grace else {
        invalid!(grace => "missing");
    };
    let Ok(grace) = period(grace.as_deref(), current.relationship_grace.as_ref()) else {
        invalid!(grace => "period");
    };
    policy.relationship_grace = grace;
    let Sometimes::Present(self_declared) = &input.self_declared else {
        invalid!(selfDeclared => "missing");
    };
    let Ok(self_declared) = period(
        self_declared.as_deref(),
        current.self_declared_care.as_ref(),
    ) else {
        invalid!(selfDeclared => "period");
    };
    policy.self_declared_care = self_declared;
    let Ok(justifications) = rows(
        current.justifications.as_ref(),
        &input.justifications,
        |row| row.kept,
        |_, _| Ok(()),
        |row, _| justification(row),
    ) else {
        invalid!(justifications => "row");
    };
    policy.justifications = justifications;
    let Ok(classifications) = rows(
        current.classifications.as_ref(),
        &input.classifications,
        |row| row.kept,
        |row, kept| rename(&mut kept.name, row.name.as_deref()),
        |row, first| {
            classification(
                row,
                first.map_or("id2", |first| first.archetype_node_id.as_str()),
            )
        },
    ) else {
        invalid!(classifications => "row");
    };
    policy.classifications = classifications;
    policy.concealed_confidentialities = concealed(
        current.concealed_confidentialities.as_ref(),
        &input.concealed,
    );
    let Ok(rules) = directives(current.rules.as_ref(), &input.rules, "id15", |row, node| {
        directive(row, node, DirectiveKind::ControllerRule)
    }) else {
        invalid!(rules => "row");
    };
    policy.rules = rules;
    let Ok(catalogue) = directives(
        current.catalogue.as_ref(),
        &input.catalogue,
        "id6",
        accepted,
    ) else {
        invalid!(catalogue => "row");
    };
    policy.catalogue = catalogue;
    let Ok(restrictions) = rows(
        current.log_restrictions.as_ref(),
        &input.restrictions,
        |row| row.kept,
        |row, kept| rename(&mut kept.name, row.name.as_deref()),
        |row, first| {
            restriction(
                row,
                first.map_or("id11", |first| first.archetype_node_id.as_str()),
            )
        },
    ) else {
        invalid!(restrictions => "row");
    };
    policy.log_restrictions = restrictions;
    let Sometimes::Present(log_period) = &input.log_period else {
        invalid!(logPeriod => "missing");
    };
    let Ok(retention) = retention(
        current.log_retention.as_ref(),
        log_period.as_deref(),
        input.in_union,
    ) else {
        invalid!(logPeriod => "period");
    };
    policy.log_retention = retention;
    Ok(policy)
}

/// A list member's next items: a kept row carries its stored item as `keep`
/// changes it, any other the item `add` makes with the first stored item at
/// hand.
///
/// # Errors
/// [`Unfit`] for a row the member cannot hold, or an item kept twice.
fn rows<T: Clone, R>(
    stored: Option<&NonEmptyVec<T>>,
    posted: &[R],
    kept: impl Fn(&R) -> Option<usize>,
    keep: impl Fn(&R, &mut T) -> Result<(), Unfit>,
    add: impl Fn(&R, Option<&T>) -> Result<T, Unfit>,
) -> Result<Option<NonEmptyVec<T>>, Unfit> {
    let stored = stored.map_or(&[][..], |list| list);
    let mut seen = BTreeSet::new();
    posted
        .iter()
        .map(|row| match kept(row) {
            Some(place) if seen.insert(place) => {
                let mut item = stored.get(place).ok_or(Unfit)?.clone();
                keep(row, &mut item)?;
                Ok(item)
            }
            Some(_) => Err(Unfit),
            None => add(row, stored.first()),
        })
        .collect::<Result<Vec<T>, Unfit>>()
        .map(present_nonempty)
}

/// The next directives of `rules` or `catalogue`; `node` is the archetype
/// node of an added one while the member holds none.
fn directives(
    stored: Option<&NonEmptyVec<AccessDirective>>,
    posted: &[DirectiveInput],
    node: &str,
    add: impl Fn(&DirectiveInput, &str) -> Result<AccessDirective, Unfit>,
) -> Result<Option<NonEmptyVec<AccessDirective>>, Unfit> {
    rows(
        stored,
        posted,
        |row| row.kept,
        |row, kept| {
            kept.emergency_override = row.emergency;
            rename(&mut kept.name, row.name.as_deref())
        },
        |row, first| {
            add(
                row,
                first.map_or(node, |first| first.archetype_node_id.as_str()),
            )
        },
    )
}

/// The text a row has to give.
fn required(value: Option<&str>) -> Result<&str, Unfit> {
    value.ok_or(Unfit)
}

/// A `DV_TEXT` of `value`.
fn text(value: &str) -> DvText {
    DvText::DvText(DvTextData {
        value: value.to_owned(),
        hyperlink: None,
        formatting: None,
        mappings: None,
        language: None,
        encoding: None,
    })
}

/// Gives `name` the posted text, leaving a name that did not change as it is
/// stored.
fn rename(name: &mut DvText, posted: Option<&str>) -> Result<(), Unfit> {
    let posted = required(posted)?;
    if crate::views::composition::text(name) != posted {
        *name = text(posted);
    }
    Ok(())
}

/// The period `posted` writes: `None` for an empty one, the stored one
/// when it did not change, else a whole number of one calendar unit.
fn period(posted: Option<&str>, stored: Option<&DvDuration>) -> Result<Option<DvDuration>, Unfit> {
    let Some(posted) = posted else {
        return Ok(None);
    };
    if let Some(stored) = stored.filter(|stored| stored.value == posted) {
        return Ok(Some(stored.clone()));
    }
    let amount = posted
        .strip_prefix('P')
        .and_then(|rest| rest.strip_suffix(['Y', 'M', 'W', 'D']))
        .ok_or(Unfit)?;
    if amount.starts_with('0')
        || !(1..=5).contains(&amount.len())
        || !amount.bytes().all(|digit| digit.is_ascii_digit())
    {
        return Err(Unfit);
    }
    Ok(Some(DvDuration {
        normal_status: None,
        normal_range: None,
        other_reference_ranges: None,
        magnitude_status: None,
        accuracy: None,
        accuracy_is_percent: None,
        value: posted.to_owned(),
    }))
}

/// The term of the group `T` with `code`.
fn term<T: Term>(code: &str) -> Result<T, Unfit> {
    T::ALL
        .iter()
        .copied()
        .find(|term| term.code() == code)
        .ok_or(Unfit)
}

/// The terms of the group `T` the `codes` name.
fn terms<T: Term>(codes: &[String]) -> Result<Option<NonEmptyVec<DvCodedText>>, Unfit> {
    codes
        .iter()
        .map(|code| term::<T>(code).map(Term::coded))
        .collect::<Result<Vec<_>, Unfit>>()
        .map(present_nonempty)
}

/// The confidentiality level with `code`.
fn level(code: &str) -> Result<Confidentiality, Unfit> {
    Confidentiality::ALL
        .into_iter()
        .find(|level| level.code() == code)
        .ok_or(Unfit)
}

/// A data scope of the archetype `id`.
fn archetype_scope(id: &str) -> Result<AccessDataScope, Unfit> {
    // NOTE: openEHR BASE 1.2.0, ARCHETYPE_ID: rm_originator-rm_name-rm_entity.concept.version.
    let (entity, concept) = id.split_once('.').ok_or(Unfit)?;
    let (name, version) = concept.rsplit_once(".v").ok_or(Unfit)?;
    let named = entity.split('-').filter(|part| !part.is_empty()).count() == 3
        && !name.is_empty()
        && version
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
        && !version.is_empty();
    if !named {
        return Err(Unfit);
    }
    Ok(AccessDataScope {
        objects: None,
        templates: None,
        archetypes: Some(NonEmptyVec::of(ArchetypeId {
            value: id.to_owned(),
        })),
        categories: None,
        sensitivities: None,
        confidentialities: None,
        origins: None,
        episodes: None,
        recorded: None,
    })
}

/// The justification `row` adds: open to every professional, for one or more
/// of [`PURPOSES`].
fn justification(row: &JustificationInput) -> Result<AccessJustification, Unfit> {
    let purposes = row
        .purposes
        .iter()
        .map(|code| {
            PURPOSES
                .iter()
                .find(|(known, _)| known == code)
                .map(|(code, rubric)| coded_text(ACT_REASON, code, rubric))
                .ok_or(Unfit)
        })
        .collect::<Result<Vec<_>, Unfit>>()?;
    Ok(AccessJustification {
        purposes: NonEmptyVec::new(purposes).map_err(|_empty| Unfit)?,
        applies_to: None,
        emergency: row.emergency,
    })
}

/// The classification `row` adds at the archetype node `node`.
fn classification(row: &ClassificationInput, node: &str) -> Result<AccessClassification, Unfit> {
    Ok(AccessClassification {
        name: text(required(row.name.as_deref())?),
        archetype_node_id: node.to_owned(),
        uid: None,
        links: None,
        archetype_details: None,
        feeder_audit: None,
        data: archetype_scope(required(row.archetype.as_deref())?)?,
        sensitivities: None,
        confidentiality: Some(level(required(row.level.as_deref())?)?.coded()),
    })
}

/// The concealed levels: a stored one the form offers no choice for stays, a
/// stored one that is still chosen stays as written.
fn concealed(
    stored: Option<&NonEmptyVec<DvCodedText>>,
    chosen: &[String],
) -> Option<NonEmptyVec<DvCodedText>> {
    let offered = [Confidentiality::Restricted, Confidentiality::VeryRestricted];
    let picked = |code: &str| chosen.iter().any(|chosen| chosen == code);
    let mut levels: Vec<DvCodedText> = stored
        .into_iter()
        .flatten()
        .filter(|kept| {
            let code = kept.defining_code.code_string.as_str();
            picked(code) || !offered.iter().any(|level| level.code() == code)
        })
        .cloned()
        .collect();
    for level in offered {
        let held = levels
            .iter()
            .any(|kept| kept.defining_code.code_string == level.code());
        if picked(level.code()) && !held {
            levels.push(level.coded());
        }
    }
    present_nonempty(levels)
}

/// The directive `row` adds, of `kind`, at the archetype node `node`.
///
/// # Errors
/// [`Unfit`] for a row the policy cannot hold, and for one that does not say
/// whom or what it covers, which an empty `caller` or `archetype` does.
fn directive(
    row: &DirectiveInput,
    node: &str,
    kind: DirectiveKind,
) -> Result<AccessDirective, Unfit> {
    let (Sometimes::Present(caller), Sometimes::Present(archetype)) = (&row.caller, &row.archetype)
    else {
        return Err(Unfit);
    };
    let applies_to = match caller.as_deref() {
        Some(caller) => Some(NonEmptyVec::of(AccessActorScope {
            party: None,
            role: None,
            relationship: None,
            care_roles: None,
            care_path: None,
            organisation_type: None,
            caller_kind: Some(term::<CallerKind>(caller)?.coded()),
        })),
        None => None,
    };
    let data = match archetype.as_deref() {
        Some(id) => Some(NonEmptyVec::of(archetype_scope(id)?)),
        None => None,
    };
    Ok(AccessDirective {
        name: text(required(row.name.as_deref())?),
        archetype_node_id: node.to_owned(),
        uid: None,
        links: None,
        archetype_details: None,
        feeder_audit: None,
        kind: kind.coded(),
        effect: term::<Effect>(required(row.effect.as_deref())?)?.coded(),
        applies_to,
        operations: terms::<OperationClass>(&row.operations)?,
        purposes: None,
        data,
        time_validity: None,
        emergency_override: row.emergency,
        exceptions: None,
        instructed_by: None,
        instructed: None,
        legal_grounds: None,
        evidence: None,
        identifiers: None,
        details: None,
    })
}

/// The catalogue directive `row` adds, which a subject accepts by its
/// identifier (`Catalogue_identified`). A restriction denies and an opt-out
/// denies the whole record (`Restriction_denies`,
/// `Opt_out_denies_whole_record`).
fn accepted(row: &DirectiveInput, node: &str) -> Result<AccessDirective, Unfit> {
    let kind = term::<DirectiveKind>(required(row.kind.as_deref())?)?;
    let denies = matches!(kind, DirectiveKind::Restriction | DirectiveKind::OptOut);
    if !acceptable(kind) || denies && row.effect.as_deref() != Some(Effect::Deny.code()) {
        return Err(Unfit);
    }
    let mut accepted = directive(row, node, kind)?;
    if kind == DirectiveKind::OptOut && accepted.data.is_some() {
        return Err(Unfit);
    }
    accepted.identifiers = Some(NonEmptyVec::of(DvIdentifier {
        issuer: row.issuer.clone(),
        assigner: None,
        id: required(row.identifier.as_deref())?.to_owned(),
        r#type: None,
    }));
    Ok(accepted)
}

/// The log restriction `row` adds at the archetype node `node`.
fn restriction(row: &RestrictionInput, node: &str) -> Result<AccessLogRestriction, Unfit> {
    Ok(AccessLogRestriction {
        name: text(required(row.name.as_deref())?),
        archetype_node_id: node.to_owned(),
        uid: None,
        links: None,
        archetype_details: None,
        feeder_audit: None,
        accessor_kinds: terms::<AccessorKind>(&row.accessors)?.ok_or(Unfit)?,
        withheld: terms::<Withheld>(&row.withheld)?.ok_or(Unfit)?,
        legal_grounds: NonEmptyVec::of(coded_text(
            required(row.terminology.as_deref())?,
            required(row.code.as_deref())?,
            required(row.ground.as_deref())?,
        )),
    })
}

/// The next log retention: none stays none until the form declares one, and
/// the legal bounds stay as stored.
fn retention(
    stored: Option<&AccessLogRetention>,
    posted: Option<&str>,
    in_union: bool,
) -> Result<Option<AccessLogRetention>, Unfit> {
    let kept = stored.and_then(|stored| stored.period.as_ref());
    let period = period(posted, kept)?;
    // NOTE: our own design, the CDR keeps a log entry for whole years or whole days alone.
    if period
        .as_ref()
        .is_some_and(|period| Some(period) != kept && !period.value.ends_with(['Y', 'D']))
    {
        return Err(Unfit);
    }
    Ok(match stored {
        Some(stored) => Some(AccessLogRetention {
            in_union,
            period,
            ..stored.clone()
        }),
        None if period.is_none() && !in_union => None,
        None => Some(AccessLogRetention {
            name: text("Access log retention"),
            archetype_node_id: "id18".to_owned(),
            uid: None,
            links: None,
            archetype_details: None,
            feeder_audit: None,
            in_union,
            period,
            floors: None,
            ceilings: None,
        }),
    })
}
