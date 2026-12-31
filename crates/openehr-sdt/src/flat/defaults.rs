// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The `ctx/` defaults a COMPOSITION build applies (ITS-REST
//! `simplified_formats/master06-context_information.adoc`).

use openehr_rm::v1_2::access;
use openehr_rm::v1_2::access::{RmObject, RmRef};

use crate::flat::build::is_entry_family;
use crate::flat::ctx;
use crate::flat::error::FlatError;
use crate::flat::room::{Room, json_len};
use crate::flat::typed::{self, Build, Obj, o, s};

/// Apply the composition-level context (`master06`: language, territory,
/// composer, and the EVENT_CONTEXT when warranted).
pub(crate) fn apply_composition_ctx(
    comp: &mut dyn RmObject,
    defaults: &ctx::CtxDefaults,
    explicit_event_context: bool,
) -> Result<(), FlatError> {
    if !comp.is_set("language")
        && let Some(language) = defaults.language_code_phrase()?
    {
        comp.put("language", o(language))?;
    }
    if !comp.is_set("territory")
        && let Some(territory) = defaults.territory_code_phrase()?
    {
        comp.put("territory", o(territory))?;
    }
    if let Some(composer) = &defaults.composer {
        comp.or_put("composer", || Ok(o(composer.clone_box())))?;
    }
    // An EVENT_CONTEXT is built only from expressed context content (RM ehr
    // master05 §"Persistent Compositions may optionally have an Event context").
    if !explicit_event_context && !comp.is_set("context") {
        return Ok(());
    }
    comp.or_put("context", || Ok(o(access::construct("EVENT_CONTEXT")?)))?;
    let Some(context) = comp.object_mut("context") else {
        return Ok(());
    };
    context.or_put("start_time", || Ok(o(typed::dv_date_time(&defaults.time)?)))?;
    context.or_put("setting", || Ok(o(defaults.setting()?)))?;
    if let Some(end_time) = &defaults.end_time {
        context.or_put("end_time", || Ok(o(typed::dv_date_time(end_time)?)))?;
    }
    if let Some(location) = &defaults.location {
        context.or_put("location", || Ok(s(location.as_str())))?;
    }
    if let Some(facility) = &defaults.health_care_facility {
        context.or_put("health_care_facility", || Ok(o(facility.clone_box())))?;
    }
    default_list(context, "participations", &defaults.participations)
}

/// Fills the list `attribute` of `obj` with `default` where the document states
/// none of it.
fn default_list(obj: &mut dyn RmObject, attribute: &str, default: &[Obj]) -> Result<(), FlatError> {
    if !obj.is_set(attribute) {
        for value in default {
            obj.push_obj(attribute, value.clone_box())?;
        }
    }
    Ok(())
}

/// The `ctx/link` LOCATABLE links on the root (master06 §link).
pub(crate) fn apply_root_links(
    root: &mut dyn RmObject,
    defaults: &ctx::CtxDefaults,
) -> Result<(), FlatError> {
    default_list(root, "links", &defaults.links)
}

/// The `ctx/` defaults that each node of a kind takes a copy of, the lengths of those copies
/// and the room they share.
pub(crate) struct NodeDefaults<'a> {
    values: &'a ctx::CtxDefaults,
    names: &'a Room,
    language: usize,
    provider: usize,
    workflow: usize,
    participations: usize,
    current_state: usize,
}

impl<'a> NodeDefaults<'a> {
    /// The defaults `values`, each copy of which is taken from `names`.
    ///
    /// # Errors
    /// [`FlatError`] for a default that does not build or serialize.
    pub(crate) fn new(values: &'a ctx::CtxDefaults, names: &'a Room) -> Result<Self, FlatError> {
        let len = |object: Option<&Obj>| object.map_or(Ok(0), |object| json_len(&**object));
        let mut participations = 0;
        for participation in &values.participations {
            participations += json_len(&**participation)?;
        }
        Ok(Self {
            values,
            names,
            language: len(values.language_code_phrase()?.as_ref())?,
            provider: len(values.provider.as_ref())?,
            workflow: len(values.work_flow_id.as_ref())?,
            participations,
            current_state: len(values.action_ism_current_state.as_ref())?,
        })
    }

    /// `text` as a value, its copy taken first.
    ///
    /// # Errors
    /// [`FlatError::TooLarge`] when there is no room for it.
    fn text<'t>(&self, text: &'t str) -> Result<&'t str, FlatError> {
        self.names.fit(text.len())?;
        Ok(text)
    }

    /// A copy of `object`, whose length is `len`.
    ///
    /// # Errors
    /// [`FlatError::TooLarge`] when there is no room for it.
    fn copy(&self, object: &Obj, len: usize) -> Result<Obj, FlatError> {
        self.names.fit(len)?;
        Ok(object.clone_box())
    }
}

/// The per-node `ctx/` defaults of [`crate::flat::build`]'s completion walk: the ENTRY,
/// OBSERVATION, ACTION, INSTRUCTION and ACTIVITY defaults of master06.
pub(crate) fn apply_node_defaults(
    obj: &mut dyn RmObject,
    defaults: &NodeDefaults<'_>,
) -> Result<(), FlatError> {
    let rm_type = obj.rm_type();
    apply_common_entry_defaults(obj, rm_type, defaults)?;
    match rm_type {
        "OBSERVATION" => apply_observation_defaults(obj, defaults),
        "ACTION" => apply_action_defaults(obj, defaults),
        "INSTRUCTION" => match &defaults.values.instruction_narrative {
            Some(narrative) => obj.or_put("narrative", || {
                Ok(o(typed::dv_text(defaults.text(narrative)?)?))
            }),
            None => Ok(()),
        },
        "ACTIVITY" => match &defaults.values.activity_timing {
            // The formalism of every `timing` example of master05 §§INSTRUCTION, ACTIVITY.
            Some(timing) => obj.or_put("timing", || {
                Ok(o(typed::make(
                    "DV_PARSABLE",
                    [
                        ("value", s(defaults.text(timing)?)),
                        ("formalism", s("timing")),
                    ],
                )?))
            }),
            None => Ok(()),
        },
        _ => Ok(()),
    }
}

/// The defaults every ENTRY subtype takes: language, encoding, provider,
/// workflow id and participations.
fn apply_common_entry_defaults(
    obj: &mut dyn RmObject,
    rm_type: &str,
    defaults: &NodeDefaults<'_>,
) -> Result<(), FlatError> {
    if !is_entry_family(rm_type) {
        return Ok(());
    }
    if !obj.is_set("language")
        && let Some(language) = defaults.values.language_code_phrase()?
    {
        defaults.names.fit(defaults.language)?;
        obj.put("language", o(language))?;
    }
    obj.or_put("encoding", || {
        Ok(o(typed::code_phrase("IANA_character-sets", "UTF-8")?))
    })?;
    if let Some(provider) = &defaults.values.provider {
        obj.or_put("provider", || {
            Ok(o(defaults.copy(provider, defaults.provider)?))
        })?;
    }
    if let Some(wf) = &defaults.values.work_flow_id {
        obj.or_put("workflow_id", || {
            Ok(o(defaults.copy(wf, defaults.workflow)?))
        })?;
    }
    if !obj.is_set("other_participations") {
        defaults.names.fit(defaults.participations)?;
    }
    default_list(obj, "other_participations", &defaults.values.participations)
}

/// The OBSERVATION defaults: the HISTORY origin (`ctx/history_origin`, else
/// the earliest event time, master05 §OBSERVATION, else the context time),
/// and each EVENT's time, the origin (master06 §time), in its `data` and its
/// `state`, the two histories RM `observation.adoc` gives it.
fn apply_observation_defaults(
    obj: &mut dyn RmObject,
    defaults: &NodeDefaults<'_>,
) -> Result<(), FlatError> {
    for attribute in ["data", "state"] {
        if let Some(history) = obj.object_mut(attribute) {
            apply_history_defaults(history, defaults)?;
        }
    }
    Ok(())
}

/// The origin and event times of one `HISTORY`, where the document states none.
fn apply_history_defaults(
    history: &mut dyn RmObject,
    defaults: &NodeDefaults<'_>,
) -> Result<(), FlatError> {
    if !history.is_set("origin") {
        let values = defaults.values;
        let origin = values
            .history_origin
            .as_deref()
            .or_else(|| earliest_event_time(history))
            .unwrap_or(&values.time);
        let origin = typed::dv_date_time(defaults.text(origin)?)?;
        history.put("origin", o(origin))?;
    }
    let Some(RmRef::Object(origin_now)) = history.attribute("origin") else {
        return Ok(());
    };
    let (origin_len, origin_now) = (json_len(origin_now)?, origin_now.clone_box());
    let Some(events) = history.items_mut("events") else {
        return Ok(());
    };
    for ev in events {
        ev.or_put("time", || Ok(o(defaults.copy(&origin_now, origin_len)?)))?;
    }
    Ok(())
}

/// The earliest event time of `history` as written, compared as instants;
/// `None` when none reads.
fn earliest_event_time(history: &dyn RmObject) -> Option<&str> {
    history
        .items("events")?
        .filter_map(|event| typed::str_at(event, &["time", "value"]))
        .filter_map(|time| super::instant::instant(time).map(|at| (at, time)))
        .min_by_key(|(at, _)| *at)
        .map(|(_, time)| time)
}

/// The ACTION defaults: the action time and the ISM transition's current
/// state.
fn apply_action_defaults(
    obj: &mut dyn RmObject,
    defaults: &NodeDefaults<'_>,
) -> Result<(), FlatError> {
    let values = defaults.values;
    let time = values.action_time.as_ref().unwrap_or(&values.time);
    obj.or_put("time", || Ok(o(typed::dv_date_time(defaults.text(time)?)?)))?;
    let Some(state) = &values.action_ism_current_state else {
        return Ok(());
    };
    obj.or_put("ism_transition", || {
        Ok(o(access::construct("ISM_TRANSITION")?))
    })?;
    if let Some(ism) = obj.object_mut("ism_transition") {
        ism.or_put("current_state", || {
            Ok(o(defaults.copy(state, defaults.current_state)?))
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(time: Option<&str>) -> Obj {
        let mut ev = access::construct("POINT_EVENT").unwrap();
        if let Some(time) = time {
            ev.put("time", o(typed::dv_date_time(time).unwrap()))
                .unwrap();
        }
        ev
    }

    fn observation(events: Vec<Obj>) -> Obj {
        let mut history = access::construct("HISTORY").unwrap();
        for ev in events {
            history.push_obj("events", ev).unwrap();
        }
        typed::make("OBSERVATION", [("data", o(history))]).unwrap()
    }

    fn event_time(obs: &dyn RmObject, i: usize) -> Option<String> {
        let RmRef::Object(history) = obs.attribute("data")? else {
            return None;
        };
        let ev = history.items("events")?.nth(i)?;
        typed::str_at(ev, &["time", "value"]).map(str::to_owned)
    }

    /// The default origin is the earliest event, compared as instants.
    #[test]
    fn an_unset_history_origin_is_the_earliest_event_time() {
        let mut obs = observation(vec![
            event(Some("2026-03-02T10:00:00+01:00")),
            event(Some("2026-03-02T08:30:00Z")),
            event(None),
        ]);
        let defaults = ctx::CtxDefaults {
            time: "2026-03-05T12:00:00Z".to_owned(),
            ..ctx::CtxDefaults::default()
        };
        let names = Room::of(1_000);
        let defaults = NodeDefaults::new(&defaults, &names).unwrap();
        apply_observation_defaults(&mut *obs, &defaults).unwrap();
        assert_eq!(
            typed::str_at(&*obs, &["data", "origin", "value"]),
            Some("2026-03-02T08:30:00Z")
        );
        assert_eq!(
            event_time(&*obs, 2).as_deref(),
            Some("2026-03-02T08:30:00Z"),
            "an event without a time takes the origin"
        );

        let mut none = observation(Vec::new());
        apply_observation_defaults(&mut *none, &defaults).unwrap();
        assert_eq!(
            typed::str_at(&*none, &["data", "origin", "value"]),
            Some("2026-03-05T12:00:00Z"),
            "with no event time the context time stands"
        );
    }
}
