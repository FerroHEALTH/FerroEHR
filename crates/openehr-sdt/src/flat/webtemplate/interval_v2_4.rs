// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The primitive constraints under an attribute and their intervals in the `v2_4` front end, and
//! the occurrences, existence and cardinality intervals behind a node's `min`
//! and `max` (AOM2 `master04.5` §"Conformance semantics: C_ORDERED").

#![expect(
    clippy::disallowed_types,
    reason = "a Web Template range bound is a JSON number on the wire (ITS-REST Simplified \
              Formats), so serde_json::Value is the subject matter (#1694)"
)]

use std::borrow::Cow;

use openehr_am::v2_4::aom2::constraint_model::c_attribute::CAttribute;
use openehr_am::v2_4::aom2::constraint_model::c_object::CObject;
use openehr_am::v2_4::aom2::constraint_model::primitive::c_integer::CInteger;
use openehr_am::v2_4::aom2::constraint_model::primitive::c_real::CReal;
use openehr_am::v2_4::aom2::constraint_model::primitive::c_string::CString;
use openehr_base::prelude::{Interval, MultiplicityInterval, ProperInterval};

use super::builder_v2_4::attr_children;
use super::inputs::default_string;
use super::limits;
use super::model::{WebTemplateRange, WebTemplateTimes};
use openehr_rm::v1_2::access::schema;

/// A function that reads the constraints of one type under an attribute. Several of them are
/// alternatives (AOM2 `c_attribute.adoc`, `children`) and are read as one that admits what
/// any of them does; one that constrains nothing leaves the value open.
macro_rules! primitive_under {
    ($name:ident, $type:ident) => {
        pub(super) fn $name<'a>(co: &'a CObject, name: &str) -> Option<Cow<'a, $type>> {
            let mut all = attr_children(co, name).filter_map(|c| match c {
                CObject::$type(held) => Some(held),
                _ => None,
            });
            let first = all.next()?;
            let mut held = Cow::Borrowed(first);
            for other in all {
                let joined = held.to_mut();
                let either = joined.constraint.take().zip(other.constraint.as_ref());
                joined.constraint = either
                    .filter(|(one, two)| !one.is_empty() && !two.is_empty())
                    .map(|(one, two)| [one, two.clone()].concat());
                if joined.constraint.is_none() {
                    break;
                }
            }
            Some(held)
        }
    };
}

primitive_under!(cstring_under, CString);
primitive_under!(creal_under, CReal);
primitive_under!(cinteger_under, CInteger);

/// The one interval of a constraint, which an input range can carry; never the
/// first of several.
pub(super) fn sole_interval<T>(constraint: Option<&Vec<Interval<T>>>) -> Option<&Interval<T>> {
    match constraint.map(Vec::as_slice) {
        Some([iv]) => Some(iv),
        _ => None,
    }
}

/// The values of a constraint made of two or more point intervals (the ADL2
/// list form `{10, 15, 20}`, ADL2 `master04.5-cadl_primitive_types.adoc`
/// §"List of Integers").
pub(super) fn point_list<T: Clone>(constraint: Option<&Vec<Interval<T>>>) -> Option<Vec<T>> {
    let ivs = constraint.filter(|ivs| ivs.len() > 1)?;
    ivs.iter()
        .map(|iv| match iv {
            Interval::PointInterval(p) => p.lower.clone(),
            Interval::ProperInterval(_) => None,
        })
        .collect()
}

/// The ranges of a constraint of two or more non-point intervals, or `None`,
/// including when one interval is unbounded at both ends.
pub(super) fn range_union<T>(
    constraint: Option<&Vec<Interval<T>>>,
    range: fn(&Interval<T>) -> Option<WebTemplateRange>,
) -> Option<Vec<WebTemplateRange>> {
    let ivs = constraint.filter(|ivs| ivs.len() > 1)?;
    if ivs
        .iter()
        .all(|iv| matches!(iv, Interval::PointInterval(_)))
    {
        return None;
    }
    ivs.iter().map(range).collect()
}

/// A `WebTemplateRange` from a `C_REAL` interval (bounds + inclusivity ops).
pub(super) fn real_range(iv: &Interval<f64>) -> Option<WebTemplateRange> {
    let (lower, upper) = ends(iv)?;
    limits::range(lower, upper)
}

/// A `WebTemplateRange` from a `C_INTEGER` interval (used for count/precision).
pub(super) fn int_range(iv: &Interval<i32>) -> Option<WebTemplateRange> {
    let (lower, upper) = ends(iv)?;
    limits::whole_range(lower, upper)
}

/// The ranges of a constraint on a date, a time or a duration, each limit written by `text`;
/// none when one of its intervals is open at both ends.
fn time_ranges<T: Clone>(
    constraint: Option<&Vec<Interval<T>>>,
    text: fn(T) -> String,
) -> Vec<WebTemplateRange> {
    let range = |iv: &Interval<T>| {
        let ((lower, from), (upper, to)) = ends(iv)?;
        limits::range((lower.map(text), from), (upper.map(text), to))
    };
    let ranges: Option<Vec<_>> = constraint.into_iter().flatten().map(range).collect();
    ranges.unwrap_or_default()
}

/// What the dates, times or durations constrained on `value` admit.
pub(super) fn times(co: &CObject) -> Vec<WebTemplateTimes> {
    let one = |child: &CObject| {
        let (pattern, ranges) = match child {
            CObject::CDate(c) => (
                &c.pattern_constraint,
                time_ranges(c.constraint.as_ref(), |v| v.value),
            ),
            CObject::CDateTime(c) => (
                &c.pattern_constraint,
                time_ranges(c.constraint.as_ref(), |v| v.value),
            ),
            CObject::CTime(c) => (
                &c.pattern_constraint,
                time_ranges(c.constraint.as_ref(), |v| v.value),
            ),
            CObject::CDuration(c) => (
                &c.pattern_constraint,
                time_ranges(c.constraint.as_ref(), |v| v.value),
            ),
            _ => return None,
        };
        Some(WebTemplateTimes {
            pattern: pattern.clone(),
            ranges,
        })
    };
    limits::any_time(attr_children(co, "value").filter_map(one).collect())
}

/// The two ends of an interval, `None` for a multiplicity, which constrains no value.
fn ends<T: Clone>(iv: &Interval<T>) -> Option<(limits::End<T>, limits::End<T>)> {
    match iv {
        Interval::PointInterval(p) => {
            let point = p.lower.clone().filter(|_| !p.lower_unbounded);
            Some(((point.clone(), true), (point, true)))
        }
        Interval::ProperInterval(ProperInterval::ProperInterval(p)) => Some((
            (
                p.lower.clone().filter(|_| !p.lower_unbounded),
                p.lower_included,
            ),
            (
                p.upper.clone().filter(|_| !p.upper_unbounded),
                p.upper_included,
            ),
        )),
        Interval::ProperInterval(ProperInterval::MultiplicityInterval(_)) => None,
    }
}

pub(super) fn point_i32(iv: &Interval<i32>) -> Option<i32> {
    match iv {
        Interval::PointInterval(p) => p.lower,
        Interval::ProperInterval(_) => None,
    }
}

pub(super) fn point_f64(iv: &Interval<f64>) -> Option<f64> {
    match iv {
        Interval::PointInterval(p) => p.lower,
        Interval::ProperInterval(_) => None,
    }
}

/// `(min, max)` from the effective occurrences of `object` under the attribute
/// `owner` of the class `owner_type`.
///
/// AOM2 `master04.5` §Occurrences inferencing rules: a node that states none
/// has the lower bound 0 and the upper bound of the owning attribute's
/// cardinality, or else the one the reference model gives the attribute: open
/// for a container and 1 for a single value. A root has no owner and occurs at
/// most once in its document.
pub(super) fn occurrences(
    object: &CObject,
    owner: Option<&CAttribute>,
    owner_type: Option<&str>,
) -> (Option<i32>, i32) {
    let Some(owner) = owner else {
        return object.occurrences().map_or((Some(0), 1), occ);
    };
    // NOTE: no class of the RM bounds a container of structure above (RM Release 1.1.0), so an
    // attribute is open or single; one the model does not declare is what the template says.
    let of_model = |class: &str, attribute: &str| {
        let multiple = owner.is_multiple
            || schema::attribute(class, attribute).is_some_and(|declared| declared.multiple);
        MultiplicityInterval {
            lower: Some(0),
            upper: (!multiple).then_some(1),
            lower_unbounded: false,
            upper_unbounded: multiple,
            lower_included: true,
            upper_included: !multiple,
        }
    };
    occ(&object.effective_occurrences(Some(owner), owner_type, &of_model))
}

/// `(min, max)` from a set occurrences, existence or cardinality interval;
/// an unbounded upper end is `-1`.
pub(super) fn occ(iv: &MultiplicityInterval) -> (Option<i32>, i32) {
    let min = if iv.lower_unbounded { None } else { iv.lower };
    let max = if iv.upper_unbounded {
        -1
    } else {
        iv.upper.unwrap_or_else(|| iv.lower.unwrap_or(0))
    };
    (min, max)
}

/// Whether an AOM2 interval-list constraint admits `value`: an absent or empty
/// list is no constraint, else any member interval must `has` it
/// (AM `UML/classes/org.openehr.am.aom2.c_integer.adoc` §`constraint`).
pub(super) fn admits<T: PartialOrd>(constraint: Option<&Vec<Interval<T>>>, value: &T) -> bool {
    constraint.is_none_or(|intervals| {
        intervals.is_empty() || intervals.iter().any(|interval| interval.has(value))
    })
}

/// The `defaultValue` of a `C_INTEGER`: its assumed value when integral and
/// admitted (the generated AOM2 model carries `assumed_value` as a Real).
pub(super) fn integer_default(ci: &CInteger) -> Option<serde_json::Value> {
    let rendered = ci.assumed_value?.to_string();
    let value = rendered.parse::<i32>().ok()?;
    admits(ci.constraint.as_ref(), &value).then(|| default_string(&value))
}

/// The `defaultValue` of a `C_REAL`: its assumed value when admitted.
pub(super) fn real_default(cr: &CReal) -> Option<serde_json::Value> {
    cr.assumed_value
        .filter(|v| admits(cr.constraint.as_ref(), v))
        .map(|v| default_string(&v))
}

#[cfg(test)]
mod default_value_tests {
    use openehr_am::v2_4::aom2::constraint_model::primitive::c_integer::CInteger;
    use openehr_am::v2_4::aom2::constraint_model::primitive::c_real::CReal;
    use openehr_base::prelude::{Interval, PointInterval, ProperInterval, ProperIntervalData};

    use super::{integer_default, real_default};

    fn up_to<T>(lower: T, upper: T) -> Interval<T> {
        Interval::ProperInterval(ProperInterval::ProperInterval(ProperIntervalData {
            lower: Some(lower),
            upper: Some(upper),
            lower_unbounded: false,
            upper_unbounded: false,
            lower_included: true,
            upper_included: true,
        }))
    }

    fn integer(assumed: Option<f64>, constraint: Vec<Interval<i32>>) -> CInteger {
        CInteger {
            parent: None,
            soc_parent: None,
            rm_type_name: "Integer".to_owned(),
            occurrences: None,
            node_id: "id9999".to_owned(),
            alternative_ids: None,
            is_deprecated: None,
            sibling_order: None,
            default_value: None,
            assumed_value: assumed,
            is_enumerated_type_constraint: None,
            constraint: Some(constraint),
        }
    }

    fn real(assumed: Option<f64>, constraint: Vec<Interval<f64>>) -> CReal {
        CReal {
            parent: None,
            soc_parent: None,
            rm_type_name: "Real".to_owned(),
            occurrences: None,
            node_id: "id9999".to_owned(),
            alternative_ids: None,
            is_deprecated: None,
            sibling_order: None,
            default_value: None,
            assumed_value: assumed,
            is_enumerated_type_constraint: None,
            constraint: Some(constraint),
        }
    }

    fn text(v: Option<serde_json::Value>) -> Option<String> {
        v.and_then(|v| v.as_str().map(str::to_owned))
    }

    /// AOM2 `C_PRIMITIVE_OBJECT.assumed_value` becomes `defaultValue` only when
    /// the interval constraint admits it (AM `org.openehr.am.aom2.c_integer.adoc`).
    #[test]
    fn numeric_assumed_values_are_offered_when_admitted() {
        assert_eq!(
            text(integer_default(&integer(Some(3.0), vec![up_to(0, 10)]))),
            Some("3".to_owned())
        );
        assert_eq!(
            text(integer_default(&integer(Some(30.0), vec![up_to(0, 10)]))),
            None
        );
        let points = vec![Interval::PointInterval(PointInterval {
            lower: Some(2),
            upper: Some(2),
            lower_unbounded: false,
            upper_unbounded: false,
            lower_included: true,
            upper_included: true,
        })];
        assert_eq!(
            text(integer_default(&integer(Some(2.0), points))),
            Some("2".to_owned())
        );
        assert_eq!(text(integer_default(&integer(Some(2.5), Vec::new()))), None);
        assert_eq!(
            text(real_default(&real(Some(0.21), vec![up_to(0.0, 1.0)]))),
            Some("0.21".to_owned())
        );
        assert_eq!(
            text(real_default(&real(Some(21.0), vec![up_to(0.0, 1.0)]))),
            None
        );
        assert_eq!(text(real_default(&real(None, Vec::new()))), None);
    }
}
