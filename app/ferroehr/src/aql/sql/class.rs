// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How a stored value compares and orders: by the class of what is stored.
//!
//! A path that ends on the value of an `ELEMENT`, or on the `value` below it,
//! may hold any data value, so the class is known per row alone, by the `_type`
//! of the data value (QUERY master03 §Dates and Times: the type of a date/time
//! string is "inferred … from the context (metadata associated with the path)").
//! This module is the one place that says which class a value has and what is
//! compared of it; `=`, `!=`, `<`, `>`, `matches`, `ORDER BY`, `MIN`, `MAX` and
//! a comparison of two paths all read a mixed-type (`Raw`) leaf through [`key`].
//!
//! | class | values | compared by |
//! |---|---|---|
//! | number | a JSON number; a whole `DV_QUANTITY`, `DV_COUNT`, `DV_PROPORTION`, `DV_ORDINAL`, `DV_SCALE`, `DV_DURATION` | its magnitude or value (RM `data_types` master06) |
//! | date | a whole `DV_DATE` or `DV_DATE_TIME`, and its `value` | its instant (RM `data_types` master07) |
//! | time | a whole `DV_TIME`, and its `value` | its instant on one day, its offset applied |
//! | text | any other JSON string | its text |
//! | flag | a JSON Boolean | its Boolean |
//!
//! Values of two classes have no order together: a comparison of them is
//! unknown, so it keeps no row under `=`, `!=` or `NOT`. The text defines the
//! operators for primitives and `Ordered` types only (§ORDER BY); the unknown
//! answer, and the order of the classes in `ORDER BY`, `MIN` and `MAX`, are our
//! own design. Two pairs are known. A number and a Boolean equal the string they
//! are written as ([`Texts::Written`]). The `value` of a date/time is a `String`
//! (RM `data_types` master07), so with a string that names no date/time it
//! compares by its text; the text of a function or another path is read as the
//! literal of it is.
//!
//! Two whole values compare only where the RM says they do (`DV_ORDERED`
//! `is_strictly_comparable_to`): of one type, a `DV_QUANTITY` of the same units
//! and units system, a `DV_PROPORTION` of the same `type` ([`Key::Measure`]).
//! The class text names no condition for two `DV_ORDINAL`s. A bare number has no
//! unit, so a whole value compares with it by its magnitude, and `ORDER BY`,
//! `MIN` and `MAX` order by the magnitude too: no unit is converted.
//!
//! Two times that both carry an offset compare on one timeline: RM `data_types`
//! master07 §Requirements asks for the offset so that times in different
//! timezones "are comparable", and §General Approach says it places them "on the
//! same timeline". `DV_TIME.magnitude` does not name the offset. A time without
//! one is in the standard time of the session's zone, and none wraps at midnight:
//! our own design.
//!
//! A whole text, code, identifier or Boolean is no primitive and not `Ordered`,
//! so every value is unknown to it, another whole text included, and a whole
//! duration compares with a number or a duration alone: our own design, for AQL
//! says nothing of it. Its string is what `LIKE` reads, which admits a path to
//! data that "has a String representation" (§LIKE), and what `ORDER BY`, `MIN` and `MAX` go by.

use sea_query::Expr;

use crate::aql::compared::PredicatePath;
use crate::aql::ir::{Coercion, PathTarget, VersionField};

use super::ValueMode;

/// What a comparison or an order reads of a mixed-type leaf.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Key {
    /// The number of a value of the number class.
    Number,
    /// The instant of a date/time of the kinds given.
    Moment(TemporalKinds),
    /// The text of the values [`Texts`] names.
    Text(Texts),
    /// The Boolean of a value of the flag class.
    Flag,
    /// What the number or the instant of a whole value measures, equal for two
    /// that are strictly comparable; `NULL` for a primitive value.
    Measure,
    /// The amount `SUM` and `AVG` add; any other value fails the statement.
    Amount,
    /// The record `MIN` and `MAX` compare, which [`extreme_answer`] reads back.
    Extreme,
}

impl Key {
    /// Whether the key asks of what data value the leaf is the `value`.
    pub(super) const fn reads_kind(self) -> bool {
        match self {
            Self::Moment(_)
            | Self::Extreme
            | Self::Text(Texts::UndatedStrings | Texts::UndatedWritten | Texts::Sorted) => true,
            Self::Number
            | Self::Flag
            | Self::Measure
            | Self::Amount
            | Self::Text(Texts::Strings | Texts::Written) => false,
        }
    }
}

/// What a test has to tell apart: a row is kept where it is true alone, so
/// unknown and false differ only under a `NOT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Truth {
    /// True from the rest.
    Two,
    /// True, false and unknown.
    Three,
}

/// Which values a text key reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Texts {
    /// Every JSON string, which `<` and `>` compare with a string that names no
    /// date/time.
    Strings,
    /// The text class alone, which `<` and `>` compare with a date/time.
    UndatedStrings,
    /// Every JSON string, and a number or a Boolean as it is written, which `=`,
    /// `!=` and `matches` compare with a string (#6090).
    Written,
    /// [`Self::Written`] without the date/times, which compare with a date/time
    /// by their instant.
    UndatedWritten,
    /// The text class, the whole texts and the flags, the last key of `ORDER BY`.
    Sorted,
}

/// The whole date/time values a temporal key reads (RM `data_types` master07
/// §Date/Time package).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TemporalKinds {
    /// A `DV_DATE` or a `DV_DATE_TIME`, which a date or date-time compares with.
    Date,
    /// A `DV_TIME`, which a time compares with.
    Time,
    /// All three: the ORDER BY key, and a literal that may be a date and a time.
    Any,
}

impl TemporalKinds {
    /// The `_type` of each value the kinds read.
    const fn types(self) -> &'static [&'static str] {
        match self {
            Self::Date => &["DV_DATE", "DV_DATE_TIME"],
            Self::Time => &["DV_TIME"],
            Self::Any => &DATE_TIME_TYPES,
        }
    }

    /// The kinds, each of which reads a text in its own way ([`reading`]).
    const fn each(self) -> &'static [Self] {
        match self {
            Self::Date => &[Self::Date],
            Self::Time => &[Self::Time],
            Self::Any => &[Self::Date, Self::Time],
        }
    }
}

/// The SQL that reads the text `text` as a date/time of `kinds`, `NULL` when it
/// is none.
///
/// A time is read after a `T`, which tells `1030` from a year.
fn reading(kinds: TemporalKinds, text: &str) -> String {
    match kinds {
        TemporalKinds::Time => format!("openehr_timestamp('T' || ltrim({text}, 'Tt'))"),
        TemporalKinds::Date | TemporalKinds::Any => format!("openehr_timestamp({text})"),
    }
}

/// The date/time of `kinds` that `text` names ([`reading`]).
pub(super) fn moment(kinds: TemporalKinds, text: Expr) -> Expr {
    Expr::cust_with_exprs(reading(kinds, "$1"), [text])
}

/// The whole date/time data values (RM `data_types` master07 §Date/Time package).
pub(crate) const DATE_TIME_TYPES: [&str; 3] = ["DV_DATE", "DV_TIME", "DV_DATE_TIME"];

/// The whole `DV_ORDERED` values whose RM magnitude or value is a number and
/// which no AQL literal types as a date/time (RM `data_types` master06 §Quantity
/// package, `DV_QUANTIFIED.magnitude`, `DV_ORDINAL.value`, `DV_SCALE.value`).
const NUMERIC_TYPES: [&str; 6] = [
    "DV_QUANTITY",
    "DV_COUNT",
    "DV_PROPORTION",
    "DV_ORDINAL",
    "DV_SCALE",
    "DV_DURATION",
];

/// The whole data values `SUM` and `AVG` add: the `DV_AMOUNT` subtypes, for
/// which the RM defines `+` "unlike descendants of `DV_ABSOLUTE_QUANTITY`,
/// such as the date/time types" (RM `data_types` §`DV_AMOUNT`).
const AMOUNT_TYPES: [&str; 4] = ["DV_QUANTITY", "DV_COUNT", "DV_PROPORTION", "DV_DURATION"];

/// The type of a whole text of the commit audit (RM `common` master05
/// §`AUDIT_DETAILS`, §`ATTESTATION`).
static AUDIT_TEXT: std::sync::LazyLock<[String; 1]> =
    std::sync::LazyLock::new(|| ["DV_TEXT".to_owned()]);

/// The primitive types whose JSON form is a number.
const NUMBERS: [&str; 4] = ["Integer", "Integer64", "Real", "Double"];

/// The candidate types of a leaf, and whether it may be the `value` of a
/// date/time ([`crate::aql::ir::LeafPath::dated`]).
#[derive(Clone, Copy)]
pub(super) struct Candidates<'a> {
    pub(super) types: &'a [String],
    pub(super) dated: bool,
}

impl<'a> Candidates<'a> {
    /// The candidates of the leaf a path target reads, none for a primitive
    /// VERSION or EHR field.
    pub(super) fn of(target: &'a PathTarget) -> Self {
        match target {
            PathTarget::Data(leaf)
            | PathTarget::EhrStatus(leaf)
            | PathTarget::Attestations { leaf, .. } => Self {
                types: leaf.types.names(),
                dated: leaf.dated,
            },
            PathTarget::Version { field, .. } => Candidates::of_field(*field),
            PathTarget::Ehr { .. } => Self {
                types: &[],
                dated: false,
            },
        }
    }

    /// The candidates of the VERSION attribute `field`, none for a primitive.
    pub(super) fn of_field(field: VersionField) -> Candidates<'static> {
        let types: &'static [String] = match field {
            VersionField::Description | VersionField::CommitAuditReason => AUDIT_TEXT.as_slice(),
            _ => &[],
        };
        Candidates {
            types,
            dated: false,
        }
    }

    /// Whether the leaf holds a whole data value or a code in every row, and so
    /// no string, number or Boolean of its own.
    fn whole(self) -> bool {
        !self.types.is_empty()
            && self
                .types
                .iter()
                .all(|t| t.starts_with("DV_") || t == "CODE_PHRASE")
    }

    /// Whether the leaf is a whole text, code, identifier or Boolean in every
    /// row, to which every value is unknown.
    pub(super) fn incomparable(self) -> bool {
        self.whole() && !self.any(&NUMERIC_TYPES) && !self.any(&DATE_TIME_TYPES)
    }

    /// Whether the leaf may be the `String` that a date/time holds.
    pub(super) fn dated_string(self, coercion: Coercion) -> bool {
        self.dated || (coercion == Coercion::Temporal && !self.whole())
    }

    /// Whether some value of the leaf may compare with a number.
    pub(super) fn counts(self) -> bool {
        !self.whole() || self.any(&NUMERIC_TYPES)
    }

    /// Whether some value of the leaf may compare with a string or a Boolean
    /// that it writes itself.
    pub(super) fn writes(self) -> bool {
        !self.whole()
    }

    /// Whether some candidate type is one of `set`.
    fn any(self, set: &[&str]) -> bool {
        self.types.iter().any(|t| set.contains(&t.as_str()))
    }

    /// Whether the leaf may hold a date/time of `kinds`.
    fn moments(self, kinds: TemporalKinds) -> bool {
        self.dated || self.any(kinds.types())
    }

    /// The kinds of date/time that a text of `named` compares with on this leaf.
    pub(super) fn kinds(self, named: Option<TemporalKinds>) -> impl Iterator<Item = TemporalKinds> {
        named
            .map_or(&[][..], TemporalKinds::each)
            .iter()
            .copied()
            .filter(move |kind| self.moments(*kind))
    }
}

/// A stored value as a statement reads it.
#[derive(Clone)]
pub(super) struct Stored {
    /// The jsonb the path reaches.
    pub(super) value: Expr,
    /// The `_type` of the data value the jsonb is the `value` of, as text, for
    /// a leaf that may be the `value` of a date/time.
    pub(super) kind: Option<Expr>,
}

impl Stored {
    /// The value `value`, whose own `_type` says what it is.
    pub(super) const fn whole(value: Expr) -> Self {
        Self { value, kind: None }
    }

    /// The `value` member of the data value `whole`.
    pub(super) fn below(whole: Expr) -> Self {
        Self {
            value: Expr::cust_with_exprs("($1 -> 'value')", [whole.clone()]),
            kind: Some(Expr::cust_with_exprs("($1 ->> '_type')", [whole])),
        }
    }

    /// `CASE <arms> END`, an arm naming the value `$1` and the kind `$2`.
    fn case(self, arms: &[String]) -> Expr {
        let sql = format!("CASE {} END", arms.join(" "));
        match self.kind {
            Some(kind) if sql.contains("$2") => Expr::cust_with_exprs(sql, [self.value, kind]),
            _ => Expr::cust_with_exprs(sql, [self.value]),
        }
    }
}

/// The SQL list of `types`, each a quoted literal of the model's own names.
fn type_list(types: &[&'static str]) -> String {
    types
        .iter()
        .map(|t| super::literal::own_text(t))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The arm that answers `then` for a whole value of one of `types`.
fn whole_arm(types: &[&'static str], then: &str) -> String {
    format!(
        "WHEN ($1 ->> '_type') IN ({}) THEN {then}",
        type_list(types)
    )
}

/// What `key` reads of `stored`, a leaf of `types`; `NULL` for a value the key
/// does not read, so a comparison with it is unknown.
pub(super) fn key(stored: Stored, key: Key, types: &[String]) -> Expr {
    let stored = if key.reads_kind() {
        stored
    } else {
        Stored::whole(stored.value)
    };
    match key {
        Key::Number => stored.case(&[
            "WHEN jsonb_typeof($1) = 'number' THEN ($1 #>> '{}'::text[])::numeric".to_owned(),
            whole_arm(&NUMERIC_TYPES, "openehr_magnitude($1)"),
        ]),
        Key::Moment(kinds) => {
            let mut arms = Vec::with_capacity(4);
            for kind in kinds.each() {
                if stored.kind.is_some() {
                    arms.push(format!(
                        "WHEN $2 IN ({}) THEN {}",
                        type_list(kind.types()),
                        reading(*kind, "($1 #>> '{}'::text[])")
                    ));
                }
                arms.push(whole_arm(kind.types(), &reading(*kind, "($1 ->> 'value')")));
            }
            stored.case(&arms)
        }
        Key::Text(Texts::Strings | Texts::UndatedStrings) => {
            let arm = scalar_arm(&stored, "'string'");
            stored.case(&[arm])
        }
        Key::Text(Texts::Written | Texts::UndatedWritten) => {
            let arm = scalar_arm(&stored, "'string', 'number', 'boolean'");
            stored.case(&[arm])
        }
        Key::Text(Texts::Sorted) => {
            let valued = [&TEXTS[..], &["DV_BOOLEAN"]].concat();
            text(stored, "'string', 'boolean'", &valued, types)
        }
        Key::Flag => stored.case(&[
            "WHEN jsonb_typeof($1) = 'boolean' THEN ($1 #>> '{}'::text[])::boolean".to_owned(),
        ]),
        // NOTE: RM `data_types` `is_strictly_comparable_to`: a `DV_QUANTITY` goes by its units and
        // units system, UCUM where it is not set, a `DV_PROPORTION` by its `type`, any other by
        // its class alone.
        Key::Measure => stored.case(&["WHEN jsonb_typeof($1) = 'object' THEN \
             jsonb_build_array($1 -> '_type', $1 -> 'units', \
             coalesce($1 ->> 'units_system', 'http://unitsofmeasure.org'), $1 -> 'type')"
            .to_owned()]),
        Key::Amount => stored.case(&[
            "WHEN jsonb_typeof($1) = 'number' THEN ($1 #>> '{}'::text[])::numeric".to_owned(),
            "WHEN jsonb_typeof($1) = 'null' THEN NULL".to_owned(),
            whole_arm(&AMOUNT_TYPES, "openehr_magnitude($1)"),
            "ELSE aql_not_an_amount(coalesce($1 ->> '_type', jsonb_typeof($1)))".to_owned(),
        ]),
        Key::Extreme => extreme(stored, types),
    }
}

/// The whole values whose string is their `value`.
const TEXTS: [&str; 5] = [
    "DV_TEXT",
    "DV_CODED_TEXT",
    "DV_URI",
    "DV_EHR_URI",
    "DV_PARSABLE",
];

/// The member that is the string of a whole text, code or identifier of any of
/// `types`, or `None` when one of them has no such member (RM `data_types`
/// §`DV_TEXT`, §`CODE_PHRASE`, §`DV_IDENTIFIER`).
pub(crate) fn text_member(types: &[String]) -> Option<&'static str> {
    let all = |set: &[&str]| !types.is_empty() && types.iter().all(|t| set.contains(&t.as_str()));
    if all(&TEXTS) {
        Some("value")
    } else if all(&["CODE_PHRASE"]) {
        Some("code_string")
    } else if all(&["DV_IDENTIFIER"]) {
        Some("id")
    } else {
        None
    }
}

/// The arms that read the string of a whole value of `types`: the `value` of
/// one of `valued`, the code of a code and the id of an identifier.
///
/// A leaf that may be a primitive string has none: it is the `value` of a data
/// value, where the one whole value is the coded text of a `DV_STATE`, which
/// compares by its own `value` (RM `data_types` §`DV_STATE`).
fn string_arms(valued: &[&'static str], types: &[String]) -> Vec<String> {
    let of = |t: &str| types.iter().any(|candidate| candidate == t);
    if of("String") {
        return Vec::new();
    }
    let valued: Vec<&'static str> = valued.iter().copied().filter(|t| of(t)).collect();
    let mut arms = Vec::with_capacity(3);
    if !valued.is_empty() {
        arms.push(whole_arm(&valued, "$1 ->> 'value'"));
    }
    for (class, member) in [("CODE_PHRASE", "code_string"), ("DV_IDENTIFIER", "id")] {
        if of(class) {
            arms.push(whole_arm(
                &[class],
                &["$1 ->> ", &super::literal::own_text(member)].concat(),
            ));
        }
    }
    arms
}

/// The arm that reads the text of a JSON scalar of one of the JSON types
/// `scalars`; where the kind of `stored` was read ([`Key::reads_kind`]), of one
/// that is no date/time.
fn scalar_arm(stored: &Stored, scalars: &str) -> String {
    let undated = if stored.kind.is_some() {
        format!(" AND ($2 IN ({})) IS NOT TRUE", type_list(&DATE_TIME_TYPES))
    } else {
        String::new()
    };
    format!("WHEN jsonb_typeof($1) IN ({scalars}){undated} THEN $1 #>> '{{}}'::text[]")
}

/// The text of a JSON scalar of one of the JSON types `scalars` that is no
/// date/time, and of a whole value ([`string_arms`]).
fn text(stored: Stored, scalars: &str, valued: &[&'static str], types: &[String]) -> Expr {
    let mut arms = vec![scalar_arm(&stored, scalars)];
    arms.extend(string_arms(valued, types));
    stored.case(&arms)
}

/// The string representation of a leaf that may hold a whole value: a JSON
/// scalar as it is written, the ISO 8601 text of a date/time or a duration, and
/// the string of a text, a code or an identifier; `NULL` for any other object
/// (QUERY master03 §LIKE, §String functions).
pub(super) fn rendition(value: Expr, types: &[String]) -> Expr {
    let valued = [&TEXTS[..], &DATE_TIME_TYPES, &["DV_DURATION"]].concat();
    text(
        Stored::whole(value),
        "'string', 'number', 'boolean'",
        &valued,
        types,
    )
}

/// The record `MIN` and `MAX` compare of a mixed-type leaf: its `ORDER BY` keys
/// and then the value to answer; `NULL` for a value no key reads, which both
/// leave out. A date/time answers as it is stored, a whole number its
/// magnitude, a whole text its string: the input type "will also determine the
/// return type" (QUERY master03 §MIN, §MAX).
///
/// `OFFSET 0` keeps the planner from pulling the subqueries up, which would
/// read the value once a key.
fn extreme(stored: Stored, types: &[String]) -> Expr {
    let kind = stored
        .kind
        .clone()
        .unwrap_or_else(|| Expr::cust("NULL::text"));
    let held = Stored {
        value: Expr::cust("held_value.v"),
        kind: stored.kind.map(|_| Expr::cust("held_value.kind")),
    };
    let read = |by| key(held.clone(), by, types);
    Expr::cust_with_exprs(
        "(SELECT CASE WHEN ranked.moment IS NOT NULL OR ranked.number IS NOT NULL \
           OR ranked.written IS NOT NULL \
           THEN ROW(ranked.moment, ranked.number, ranked.written, \
             CASE WHEN jsonb_typeof(ranked.v) <> 'object' THEN ranked.v \
               WHEN ranked.number IS NOT NULL THEN to_jsonb(trim_scale(ranked.number)) \
               WHEN ranked.v ->> '_type' = 'CODE_PHRASE' THEN ranked.v -> 'code_string' \
               WHEN ranked.v ->> '_type' = 'DV_IDENTIFIER' THEN ranked.v -> 'id' \
               ELSE ranked.v -> 'value' END) END \
         FROM (SELECT held_value.v, $3 AS moment, $4 AS number, $5 AS written \
               FROM (SELECT $1 AS v, $2 AS kind OFFSET 0) held_value OFFSET 0) ranked)",
        [
            stored.value,
            kind,
            read(Key::Moment(TemporalKinds::Any)),
            read(Key::Number),
            read(Key::Text(Texts::Sorted)),
        ],
    )
}

/// The value the record `record` answers, the `MIN` or `MAX` of
/// [`Key::Extreme`] records.
pub(super) fn extreme_answer(record: Expr) -> Expr {
    Expr::cust_with_exprs("(to_jsonb($1) -> 'f4')", [record])
}

/// The keys an ORDER BY on a mixed-type leaf sorts by, most significant first:
/// the instant of a date/time, then the number, then the text. A key no
/// candidate type can carry is left out. Keys of different classes never meet,
/// and the order between classes is our own design (QUERY master03 §ORDER BY
/// orders comparable data only).
pub(super) fn order_keys(leaf: Candidates<'_>) -> Vec<Key> {
    let mut keys = Vec::with_capacity(3);
    if leaf.moments(TemporalKinds::Any) {
        keys.push(Key::Moment(TemporalKinds::Any));
    }
    if leaf.any(&NUMERIC_TYPES) || leaf.any(&NUMBERS) {
        keys.push(Key::Number);
    }
    keys.push(Key::Text(Texts::Sorted));
    keys
}

/// A class of values that have an order together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    Number,
    Date,
    Time,
    Text,
    Flag,
}

/// The typed comparison strategy of `target`: the path's own, and that of a
/// mixed-type leaf for a whole text, code, identifier or Boolean, which is no
/// string and no Boolean (see the module header).
pub(crate) fn comparison(target: &PathTarget) -> Coercion {
    compared_as(target.coercion(), Candidates::of(target).types)
}

/// [`comparison`] of a leaf of `types` whose own strategy is `coercion`.
pub(crate) fn compared_as(coercion: Coercion, types: &[String]) -> Coercion {
    let leaf = Candidates {
        types,
        dated: false,
    };
    match coercion {
        Coercion::Text | Coercion::Boolean if leaf.whole() => Coercion::Raw,
        _ => coercion,
    }
}

/// What is known of a compared path before a row is read.
#[derive(Clone, Copy)]
pub(super) struct Side<'a> {
    /// How the path is compared ([`compared_as`]).
    pub(super) coercion: Coercion,
    /// The values its leaf may hold.
    pub(super) leaf: Candidates<'a>,
}

impl<'a> Side<'a> {
    /// The side a path of `WHERE` makes.
    pub(super) fn of(target: &'a PathTarget) -> Self {
        Self {
            coercion: comparison(target),
            leaf: Candidates::of(target),
        }
    }

    /// The side a path of a predicate on a node makes.
    pub(super) fn of_path(path: &'a PredicatePath) -> Self {
        Self {
            coercion: path.coercion,
            leaf: Candidates {
                types: path.types.names(),
                dated: path.dated,
            },
        }
    }

    /// The side the VERSION attribute `field` makes.
    pub(super) fn of_field(field: VersionField) -> Side<'static> {
        let leaf = Candidates::of_field(field);
        Side {
            coercion: compared_as(field.coercion(), leaf.types),
            leaf,
        }
    }
}

/// The kinds of date/time `path` may hold.
pub(super) fn date_kinds(path: Side<'_>) -> Vec<TemporalKinds> {
    if path.coercion == Coercion::Temporal {
        return vec![TemporalKinds::Date];
    }
    path.leaf.kinds(Some(TemporalKinds::Any)).collect()
}

/// The mode that reads the strings of `path` that are no date/time, `None`
/// for a path that holds none.
pub(super) fn strings(path: Side<'_>) -> Option<ValueMode> {
    readings(path)
        .into_iter()
        .find_map(|(class, mode)| (class == Class::Text).then_some(mode))
}

/// The classes the values of `path` may have, each with the mode that reads
/// a value of it and `NULL` for any other.
fn readings(path: Side<'_>) -> Vec<(Class, ValueMode)> {
    let Side { coercion, leaf } = path;
    let one = |class| vec![(class, ValueMode::Value(coercion))];
    match coercion {
        Coercion::Magnitude => one(Class::Number),
        Coercion::Temporal => one(Class::Date),
        Coercion::Text => one(Class::Text),
        Coercion::Boolean => one(Class::Flag),
        Coercion::Raw => [
            (
                Class::Number,
                Key::Number,
                leaf.any(&NUMBERS) || leaf.any(&NUMERIC_TYPES),
            ),
            (
                Class::Date,
                Key::Moment(TemporalKinds::Date),
                leaf.moments(TemporalKinds::Date),
            ),
            (
                Class::Time,
                Key::Moment(TemporalKinds::Time),
                leaf.moments(TemporalKinds::Time),
            ),
            (
                Class::Text,
                Key::Text(Texts::UndatedStrings),
                leaf.any(&["String"]),
            ),
            (Class::Flag, Key::Flag, leaf.any(&["Boolean"])),
        ]
        .into_iter()
        .filter(|(_, _, may)| *may)
        .map(|(class, by, _)| (class, ValueMode::Raw(by)))
        .collect(),
    }
}

/// How two paths are read to compare them as one class both may have.
pub(super) struct Shared {
    /// The mode of the path on the left.
    pub(super) left: ValueMode,
    /// The mode of the path on the right.
    pub(super) right: ValueMode,
    /// Whether both may be whole values that the RM does not compare
    /// ([`Key::Measure`]).
    pub(super) measured: bool,
}

/// The readings two paths compare by, one for each class both may have; `None`
/// for two paths of one known class, which compare as that class does.
pub(super) fn shared_readings(left: Side<'_>, right: Side<'_>) -> Option<Vec<Shared>> {
    // Whether a path may reach a whole value the RM orders.
    let whole = |path: Side<'_>| path.leaf.any(&NUMERIC_TYPES) || path.leaf.any(&DATE_TIME_TYPES);
    let (one, other) = (left.leaf.types, right.leaf.types);
    let alike = matches!(one, [only] if one == other
        && !matches!(only.as_str(), "DV_QUANTITY" | "DV_PROPORTION"));
    let measured = whole(left) && whole(right) && !alike;
    if left.coercion != Coercion::Raw && left.coercion == right.coercion && !measured {
        return None;
    }
    let right = readings(right);
    Some(
        readings(left)
            .into_iter()
            .filter_map(|(class, mode)| {
                let (_, other) = right.iter().find(|(other, _)| *other == class)?;
                Some(Shared {
                    left: mode,
                    right: *other,
                    measured: measured && matches!(class, Class::Number | Class::Date),
                })
            })
            .collect(),
    )
}

/// `test` of two values whose [`Key::Measure`] are `left` and `right`; unknown
/// for two whole values that are not strictly comparable.
pub(super) fn where_comparable(left: Expr, right: Expr, test: Expr) -> Expr {
    Expr::cust_with_exprs(
        "CASE WHEN ($1 = $2) IS NOT FALSE THEN $3 END",
        [left, right, test],
    )
}
