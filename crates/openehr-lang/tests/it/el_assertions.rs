// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The Expression Language parser and the `BMM_ASSERTION` materialisation it
//! feeds.

#![expect(
    clippy::panic_in_result_fn,
    reason = "the Book ch11 test shape: `?` propagates the read/parse plumbing while the assertions ARE the test — an assertion panic is how these tests fail"
)]
#![expect(
    clippy::panic,
    reason = "integration-test fixture plumbing outside #[test] fns, which the clippy.toml allow-*-in-tests scoping does not reach"
)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use openehr_lang::v1_1::bmm_persistence::create_bmm3_model::create_bmm3_model_reporting;
use openehr_lang::v1_1::bmm_persistence::error::PBmmReadError;
use openehr_lang::v1_1::bmm_persistence::json_reader::read_schema_json;
use openehr_lang::v1_1::bmm_persistence::p_bmm_schema::PBmmSchema;
use openehr_lang::v1_1::bmm_persistence::reader::read_schema;
use openehr_lang::v1_1::bmm_persistence::validate::AssertionKind;
use openehr_lang::v1_1::bmm_persistence::validate::PBmmValidityFinding;
use openehr_lang::v1_1::bmm3::core::entity::bmm_class::BmmClass;
use openehr_lang::v1_1::bmm3::core::entity::bmm_simple_class::BmmSimpleClass;
use openehr_lang::v1_1::bmm3::expression::el_expression::ElExpression;
use openehr_lang::v1_1::el::ElBuilder;
use openehr_lang::v1_1::el::ElError;
use openehr_lang::v1_1::el::ElInterval;
use openehr_lang::v1_1::el::ElLiteral;
use openehr_lang::v1_1::el::ElMatcher;
use openehr_lang::v1_1::el::ElOperator;
use openehr_lang::v1_1::el::ElPrimitive;
use openehr_lang::v1_1::el::parse_expression_with;

use crate::vendor_bmm_schema::am_2_4_0_without_value_sets_cardinality;

/// A builder that only proves the grammar accepts a text.
struct Syntax;

impl ElBuilder for Syntax {
    type Expr = String;

    fn literal(&mut self, literal: ElLiteral, _at: usize) -> Result<String, ElError> {
        Ok(literal.value_literal())
    }
    fn self_ref(&mut self, _at: usize) -> Result<String, ElError> {
        Ok("Self".to_owned())
    }
    fn result_ref(&mut self, _at: usize) -> Result<String, ElError> {
        Ok("Result".to_owned())
    }
    fn bound_variable(&mut self, name: &str, _at: usize) -> Result<String, ElError> {
        Ok(format!("${name}"))
    }
    fn type_ref(&mut self, type_id: &str, _at: usize) -> Result<String, ElError> {
        Ok(format!("{{{type_id}}}"))
    }
    fn feature_ref(
        &mut self,
        scoper: Option<String>,
        name: &str,
        args: Option<Vec<String>>,
        _at: usize,
    ) -> Result<String, ElError> {
        let call = match args {
            None => name.to_owned(),
            Some(args) => format!("{name}({})", args.join(",")),
        };
        Ok(match scoper {
            None => call,
            Some(scoper) => format!("{scoper}.{call}"),
        })
    }
    fn binary(
        &mut self,
        operator: ElOperator,
        left: String,
        right: String,
        _at: usize,
    ) -> Result<String, ElError> {
        Ok(format!("({} {left} {right})", operator.function))
    }
    fn unary(
        &mut self,
        operator: ElOperator,
        operand: String,
        _at: usize,
    ) -> Result<String, ElError> {
        Ok(format!("({} {operand})", operator.function))
    }
    fn attached(&mut self, operand: String, _at: usize) -> Result<String, ElError> {
        Ok(format!("(attached {operand})"))
    }
    fn quantified(
        &mut self,
        universal: bool,
        variable: &str,
        collection: String,
        condition: String,
        _at: usize,
    ) -> Result<String, ElError> {
        let keyword = if universal { "for_all" } else { "there_exists" };
        Ok(format!("({keyword} {variable} {collection} {condition})"))
    }
    fn conditional(
        &mut self,
        condition: String,
        then: String,
        otherwise: String,
        _at: usize,
    ) -> Result<String, ElError> {
        Ok(format!("(if {condition} {then} {otherwise})"))
    }
    fn tuple(&mut self, items: Vec<String>, _at: usize) -> Result<String, ElError> {
        Ok(format!("[{}]", items.join(",")))
    }
    fn structure(&mut self, value: ElPrimitive, _at: usize) -> Result<String, ElError> {
        Ok(primitive(&value))
    }
    fn matches(
        &mut self,
        subject: String,
        matcher: ElMatcher,
        _at: usize,
    ) -> Result<String, ElError> {
        let range = match matcher {
            ElMatcher::Values(values) => format!("values({})", literals(&values)),
            ElMatcher::Intervals(intervals) => format!(
                "intervals({})",
                intervals.iter().map(interval).collect::<Vec<_>>().join(",")
            ),
            ElMatcher::Regex(regex) => format!("regex({regex})"),
            ElMatcher::Pattern { pattern, range } => match range {
                None => format!("pattern({pattern})"),
                Some(range) => format!("pattern({pattern}/{})", interval(&range)),
            },
        };
        Ok(format!("(matches {subject} {range})"))
    }
    fn condition_table(
        &mut self,
        branches: Vec<(String, String)>,
        otherwise: Option<String>,
        _at: usize,
    ) -> Result<String, ElError> {
        let mut rows: Vec<String> = branches
            .into_iter()
            .map(|(condition, result)| format!("({condition} {result})"))
            .collect();
        rows.extend(otherwise.map(|result| format!("(else {result})")));
        Ok(format!("(when {})", rows.join(" ")))
    }
    fn case_table(
        &mut self,
        subject: String,
        branches: Vec<(ElPrimitive, String)>,
        otherwise: Option<String>,
        _at: usize,
    ) -> Result<String, ElError> {
        let mut rows: Vec<String> = branches
            .into_iter()
            .map(|(range, result)| format!("({} {result})", primitive(&range)))
            .collect();
        rows.extend(otherwise.map(|result| format!("(else {result})")));
        Ok(format!("(case {subject} {})", rows.join(" ")))
    }
}

/// Renders literals as `a,b,c`.
fn literals(values: &[ElLiteral]) -> String {
    values
        .iter()
        .map(ElLiteral::value_literal)
        .collect::<Vec<_>>()
        .join(",")
}

/// Renders an interval in mathematical notation.
fn interval(value: &ElInterval) -> String {
    match value {
        ElInterval::Bounded { lower, upper } => {
            let lower = lower.as_ref().map_or_else(
                || "(*".to_owned(),
                |b| {
                    format!(
                        "{}{}",
                        if b.included { '[' } else { '(' },
                        b.value.value_literal()
                    )
                },
            );
            let upper = upper.as_ref().map_or_else(
                || "*)".to_owned(),
                |b| {
                    format!(
                        "{}{}",
                        b.value.value_literal(),
                        if b.included { ']' } else { ')' }
                    )
                },
            );
            format!("{lower}..{upper}")
        }
        ElInterval::Tolerance { centre, margin } => {
            format!("{}+/-{}", centre.value_literal(), margin.value_literal())
        }
    }
}

/// Renders a primitive object.
fn primitive(value: &ElPrimitive) -> String {
    match value {
        ElPrimitive::Value(literal) => literal.value_literal(),
        ElPrimitive::List(values) => format!("list({})", literals(values)),
        ElPrimitive::Array(values) => format!("array({})", literals(values)),
        ElPrimitive::Set(values) => format!("set({})", literals(values)),
        ElPrimitive::Interval(value) => interval(value),
        ElPrimitive::Map(entries) => format!(
            "map({})",
            entries
                .iter()
                .map(|(key, value)| format!("{}:{}", key.value_literal(), primitive(value)))
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

/// Parses `src` under [`Syntax`].
fn syntax(src: &str) -> Result<String, ElError> {
    parse_expression_with(src, &mut Syntax)
}

// ── the grammar, over the pinned production schemas ──────────────────────

/// The json serialisations of the component schemas `docs/VERSIONS.md` pins,
/// the files `openehr-codegen` itself reads. AM 2.4.0 is read without the one
/// attribute its `vendor_bmm_schema.rs` row adjudicates
/// ([`am_2_4_0_without_value_sets_cardinality`]).
const PINNED_SCHEMAS: &[&str] = &[
    "BASE/json/openehr_base_1.3.0.bmm.json",
    "RM/json/openehr_rm_1.2.0.bmm.json",
    "AM/json/openehr_am_1.4.0.bmm.json",
    "AM/json/openehr_am_2.4.0.bmm.json",
    "TERM/json/openehr_term_3.1.0.bmm.json",
    "LANG/json/openehr_lang_1.1.0.bmm.json",
    "LANG/json/openehr_lang_1.1.0-bmm3.bmm.json",
];

/// How many of the pinned schemas' assertion strings the EL grammar accepts.
const PARSING_ASSERTIONS: usize = 387;

/// Every distinct assertion string in the pinned schemas that the EL grammar
/// (`vendor/grammar/v1_1/{ElLexer.g4, ElParser.g4}` at openEHR-antlr4
/// `767ce213`) refuses.
///
/// The schemas write invariants in an Eiffel-flavoured syntax. Each row is
/// one of: `and then` or `or else`; typographic quotes; `for_all` with `in`
/// or `|` where `elExprForAll` takes `:` and `¦`; `:=` or `in` in an
/// assertion position; a value the schema truncated at a line break; a
/// `{TypeName}` scoper, which `elScoper` no longer has (the `{` opens a
/// `primitiveSet`); or an upper-case name called with arguments, which
/// `elFunctionCall : elLcId '(' elArgsList? ')'` does not admit. Any other
/// refusal fails the sweep.
const UNPARSABLE: &[&str] = &[
    " items.forall (i:ITEM | i.type = \"ELEMENT\")",
    "(current_revision /= Void and not is_controlled) implies current_revision.is_equal (“(uncontrolled)”)",
    "(events /= Void and then not events.is_empty) or summary /= Void",
    "(normal_range /= Void and normal_status /= Void) implies (normal_status.code_string.is_equal (“N”) xor not normal_range.has (self))",
    "(range.lower_unbounded or else range.lower.is_simple) and (range.upper_unbounded or else range.upper.is_simple)",
    "(reason.generating_type.is_equal (“DV_CODED_TEXT”) implies terminology (Terminology_id_openehr).has_code_for_group_id (Group_id_attestation_reason, reason.defining_code))",
    "Result /= Void implies (not Result.empty and then Result.for_all (item | repository (\"demographics\").all_party_relationships.has_object (item) and then repository (\"demographics\").all_party_relationships.object (item).target = self))",
    "Result := c = ‘>’ or c = ‘=’ or c = ‘<’ or c = ‘?’",
    "Result := children = Void or else children.is_empty",
    "Result := children.is_empty and not is_prohibited",
    "Result := constraint.is_empty",
    "Result := generic_parameter_defs /= Void",
    "Result = (not self or else other)",
    "Result = constraint.is_empty or else constraint.count = 1 and constraint.first.is_equal (Regex_any_string)",
    "Result = eval_type().equal( {BMM_MODEL}.boolean_type_definition())",
    "Result = existence /= Void and then existence.is_mandatory",
    "Result = existence /= Void and then existence.is_prohibited",
    "Result = is_at_code (a_code) or else is_id_code (a_code) or else is_value_code (a_code) or else is_value_set_code (a_code)",
    "Result = not (not self and then not other)",
    "Result = not (not self or else not other)",
    "Result = occurrences /= Void and then occurrences.is_prohibited",
    "Result = s in {\"=\", \"<\", \">\", \"<=\", \">=\", \"~\"}",
    "Result = type().equal( {BMM_MODEL}.boolean_type_definition())",
    "Result implies (self or else other)",
    "Result implies subject.generating_type = “PARTY_SELF”",
    "Terminology (Terminology_id_openehr).has_code_for_group_id (Group_id_setting, setting.defining_code)",
    "all_version_ids.has (a_preceding_version_uid) or else version_count = 0",
    "alternatives /= Void and then alternatives.for_all(co: C_OBJECT | co.occurrences.upper <= 1)",
    "branch_number /= Void implies branch_number.is_integer and then branch_number.as_integer >= 1",
    "branch_version /= Void implies branch_version.is_integer and then branch_version.as_integer >= 1",
    "day_validity = {VALIDITY_KIND}.disallowed implies hour_validity = {VALIDITY_KIND}.disallowed",
    "day_validity = {VALIDITY_KIND}.optional implies (hour_validity = {VALIDITY_KIND}.optional or hour_validity = {VALIDITY_KIND}.disallowed)",
    "expression /= Void and then expression.type.is_equal(“BOOLEAN”)",
    "folders /= Void implies for_all f in folders | f.type.is_equal(\"VERSIONED_FOLDER\")",
    "for_all c in compositions | c.type.is_equal (\"VERSIONED_COMPOSITION\")",
    "for_all c in contributions | c.type.is_equal(\"CONTRIBUTION\")",
    "for_all p in converters : creators.has(p) and p.arity() = 1",
    "for_all p in creators : procedures.has(p)",
    "for_all v in all_versions | v.archetype_node_id.is_equal (all_versions.first.archetype_node_id)",
    "for_all v in all_versions | v.is_persistent = all_versions.first.data.is_persistent",
    "function /= Void and then function.generating_type.is_equal (“DV_CODED_TEXT”) implies terminology (Terminology_id_openehr).has_code_for_group_id (Group_id_participation_function, function.defining_code)",
    "hour_validity = {VALIDITY_KIND}.disallowed implies minute_validity = {VALIDITY_KIND}.disallowed",
    "hour_validity = {VALIDITY_KIND}.optional implies (minute_validity = {VALIDITY_KIND}.optional or minute_validity = {VALIDITY_KIND}.disallowed)",
    "is_periodic implies events.for_all (e: EVENT | e.offset. to_seconds.mod(period.to_seconds) = 0)",
    "lifecycle_state /= Void and then terminology (Term_id_openehr).has_code_for_group_id (Group_id_version_lifecycle_state, lifecycle_state.defining_code)",
    "match = ‘<’ implies Result",
    "match = ‘>’ implies Result",
    "match = ‘?’ implies Result",
    "media_type /= Void and then code_set (Code_set_id_media_types).has_code (media_type)",
    "minute_validity = {VALIDITY_KIND}.disallowed implies second_validity = {VALIDITY_KIND}.disallowed",
    "minute_validity = {VALIDITY_KIND}.optional implies (second_validity = {VALIDITY_KIND}.optional or second_validity = {VALIDITY_KIND}.disallowed)",
    "month_validity = {VALIDITY_KIND}.disallowed implies day_validity = {VALIDITY_KIND}.disallowed",
    "month_validity = {VALIDITY_KIND}.optional implies (day_validity = {VALIDITY_KIND}.optional or day_validity = {VALIDITY_KIND}.disallowed)",
    "normal_status /= Void implies normal_status.code_string.is_equal (“N”)",
    "offset /= Void and then offset = time.diff (parent.origin)",
    "operator_def /= Void implies arity in |1..2|",
    "original_language /= void and then language /= Void",
    "parent_resource /= Void implies details.for_all (d | parent_resource.languages_available.has (d.language.code_string))",
    "relationships /= Void implies (not relationships.is_empty and then relationships.for_all (r | r.source = self)",
    "reverse_relationships /= Void implies (not reverse_relationships.empty and then reverse_relationships.for_all (item | repository (\"demographics\").all_party_relationships.has_object (item) and then repository(\"demographics\").all_party_relationships.object (item).target = self))",
    "second_validity = {VALIDITY_KIND}.disallowed implies millisecond_validity = {VALIDITY_KIND}.disallowed",
    "second_validity = {VALIDITY_KIND}.disallowed implies millisecond_validity = {VALIDITY_KIND}.disallowed Validity_is_range: validity_is_range = (range /= Void)",
    "second_validity = {VALIDITY_KIND}.optional implies (millisecond_validity = {VALIDITY_KIND}.optional or millisecond_validity = {VALIDITY_KIND}.disallowed)",
    "soc_parent /= Void or else (parent /= Void and then parent.is_second_order_constrained)",
    "source /= Void and then source.relationships.has (self)",
    "subject_is_self implies subject.generating_type = “PARTY_SELF”",
    "target /= Void and then not target.reverse_relationships.has (self)",
    "target_path /= Void and then not target_path.is_empty",
    "translations /= Void implies (description.details.for_all (d &#124;\ntranslations.has_key (d.language.code_string)))",
    "translations /= Void implies (description.details.for_all (d |\ntranslations.has_key (d.language.code_string)))",
    "trunk_version /= Void and then trunk_version.is_integer and then trunk_version.as_integer >= 1",
    "value.formalism.is_equal (“HL7:PIVL”) or value.formalism. is_equal (“HL7:EIVL”)",
    "version /= Void and then version.is_equal(archetype_id.version_id)",
];

fn read_pinned(file: &str) -> PBmmSchema {
    if file == "AM/json/openehr_am_2.4.0.bmm.json" {
        return am_2_4_0_without_value_sets_cardinality();
    }
    let full = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/openehr-codegen/vendor/bmm/components")
        .join(file);
    let src =
        std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("read {}: {e}", full.display()));
    let read = if std::path::Path::new(file)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
    {
        read_schema_json(&src)
    } else {
        read_schema(&src)
    };
    read.unwrap_or_else(|e| panic!("{file}: the pinned schema reads: {e}"))
}

/// Every assertion string of `schema`: the invariants and routine pre- and
/// post-conditions of its primitive types and its class definitions, the two
/// class maps of LANG BMM `P_BMM_SCHEMA`.
fn assertion_strings(schema: &PBmmSchema) -> Vec<String> {
    let mut out = Vec::new();
    let classes = schema
        .primitive_types
        .iter()
        .chain(schema.class_definitions.iter())
        .flat_map(BTreeMap::values);
    for class in classes {
        out.extend(
            class
                .invariants()
                .into_iter()
                .flatten()
                .map(|(_, text)| text.clone()),
        );
        for function in class.functions().into_iter().flatten().map(|(_, f)| f) {
            out.extend(
                function
                    .pre_conditions
                    .iter()
                    .flatten()
                    .map(|(_, text)| text.clone()),
            );
            out.extend(
                function
                    .post_conditions
                    .iter()
                    .flatten()
                    .map(|(_, text)| text.clone()),
            );
        }
    }
    out
}

#[test]
fn every_pinned_schema_assertion_parses_or_is_adjudicated() {
    let mut parsed = 0usize;
    let mut refused: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for file in PINNED_SCHEMAS {
        for text in assertion_strings(&read_pinned(file)) {
            match syntax(&text) {
                Ok(_) => parsed += 1,
                Err(_) => {
                    refused.insert(text);
                }
            }
        }
    }
    let registered: std::collections::BTreeSet<String> =
        UNPARSABLE.iter().map(|s| (*s).to_owned()).collect();
    assert_eq!(
        refused, registered,
        "the set of refused assertion strings drifted from the adjudicated register"
    );
    assert_eq!(
        parsed, PARSING_ASSERTIONS,
        "the number of pinned-schema assertions the EL grammar accepts changed"
    );
}

#[test]
fn boolean_post_conditions_fail_only_on_their_short_circuit_operators() -> Result<(), ElError> {
    // NOTE: `ElLexer.g4` at `767ce213` declares `SYM_THEN`, which no `ElParser.g4`
    // production uses, and no `else` token, so `and then` and `or else` are not EL (#1919).
    let boolean = [
        "Result = (not self or else other)",
        "Result = not (not self and then not other)",
        "Result = not (not self or else not other)",
        "Result implies (self or else other)",
    ];
    for text in boolean {
        assert!(
            UNPARSABLE.contains(&text),
            "{text}: in the adjudicated register"
        );
        assert!(syntax(text).is_err(), "{text}: the grammar refuses it");
        syntax(&text.replace("and then", "and").replace("or else", "or"))?;
    }
    Ok(())
}

// ── the grammar, unit by unit ────────────────────────────────────────────

#[test]
fn logical_precedence_follows_the_grammar() -> Result<(), ElError> {
    // `ElParser.g4` at `767ce213`: `elExprImplies` over `elExprOr`, where
    // `elOrBinop` is `or` or `xor` on one left-associative level, over
    // `elExprAnd`.
    assert_eq!(
        syntax("a xor b or c")?,
        "(disjunction (exclusive_disjunction a b) c)"
    );
    assert_eq!(
        syntax("a or b xor c")?,
        "(exclusive_disjunction (disjunction a b) c)"
    );
    assert_eq!(syntax("a or b and c")?, "(disjunction a (conjunction b c))");
    assert_eq!(syntax("a and b or c")?, "(disjunction (conjunction a b) c)");
    assert_eq!(
        syntax("a implies b xor c")?,
        "(implication a (exclusive_disjunction b c))"
    );
    assert_eq!(
        syntax("a xor b implies c or d")?,
        "(implication (exclusive_disjunction a b) (disjunction c d))"
    );
    assert_eq!(
        syntax("a implies b implies c")?,
        "(implication (implication a b) c)"
    );
    Ok(())
}

#[test]
fn not_binds_one_terminal() -> Result<(), ElError> {
    // `elExprNot : SYM_NOT? elExprPostfixUnary` sits under `elExprExp`, so
    // `not` takes the terminal after it and nothing more.
    assert_eq!(syntax("not a and b")?, "(conjunction (negation a) b)");
    assert_eq!(syntax("not a = b")?, "(equal (negation a) b)");
    assert_eq!(syntax("not (a = b)")?, "(negation (equal a b))");
    assert_eq!(syntax("not a ^ b")?, "(exponent (negation a) b)");
    assert_eq!(syntax("not a.b")?, "(negation a.b)");
    assert_eq!(syntax("not (not a)")?, "(negation (negation a))");
    // One optional `SYM_NOT`: a second needs parentheses.
    assert!(matches!(
        syntax("not not a"),
        Err(ElError::Parse { at: 4, .. })
    ));
    Ok(())
}

#[test]
fn equality_sits_below_comparison() -> Result<(), ElError> {
    // `elExprEquality : elExprComparison ( elEqualityBinop elExprComparison )*`.
    assert_eq!(syntax("a = b < c")?, "(equal a (less_than b c))");
    assert_eq!(syntax("a < b = c")?, "(equal (less_than a b) c)");
    assert_eq!(
        syntax("a != b >= c")?,
        "(not_equal a (greater_than_or_equal b c))"
    );
    assert_eq!(syntax("a = b = c")?, "(equal (equal a b) c)");
    assert_eq!(
        syntax("a = b and c != d")?,
        "(conjunction (equal a b) (not_equal c d))"
    );
    // `( elComparisonBinop elExprAddSub )*` admits a chain.
    assert_eq!(syntax("a < b < c")?, "(less_than (less_than a b) c)");
    Ok(())
}

#[test]
fn arithmetic_precedence_and_associativity_follow_the_grammar() -> Result<(), ElError> {
    assert_eq!(syntax("a + b * c = d")?, "(equal (add a (multiply b c)) d)");
    // `elExprExp : elExprNot ( '^' elExprExp )?` is right-recursive.
    assert_eq!(
        syntax("a ^ b ^ c = d")?,
        "(equal (exponent a (exponent b c)) d)"
    );
    assert_eq!(syntax("a - b - c")?, "(subtract (subtract a b) c)");
    assert_eq!(syntax("a - b + c")?, "(add (subtract a b) c)");
    assert_eq!(syntax("a / b * c")?, "(multiply (divide a b) c)");
    assert_eq!(syntax("a % b * c")?, "(multiply (modulo a b) c)");
    assert_eq!(syntax("a * b ^ c")?, "(multiply a (exponent b c))");
    assert_eq!(
        syntax("a + b < c * d")?,
        "(less_than (add a b) (multiply c d))"
    );
    Ok(())
}

#[test]
fn every_operator_maps_to_its_documented_function() -> Result<(), ElError> {
    // The three operator tables of `master05-expressions.adoc` §Primitive
    // Operators, which are what `EL_OPERATOR.call` carries.
    assert_eq!(syntax("a != b")?, "(not_equal a b)");
    assert_eq!(syntax("a /= b")?, "(not_equal a b)");
    assert_eq!(syntax("a \u{2260} b")?, "(not_equal a b)");
    assert_eq!(syntax("a <= b")?, "(less_than_or_equal a b)");
    assert_eq!(syntax("a \u{2265} b")?, "(greater_than_or_equal a b)");
    assert_eq!(syntax("a % b = c")?, "(equal (modulo a b) c)");
    // The word and symbol spellings `ElLexer.g4` declares.
    assert_eq!(syntax("a AND b")?, syntax("a \u{2227} b")?);
    assert_eq!(syntax("a OR b")?, syntax("a \u{2228} b")?);
    assert_eq!(syntax("a XOR b")?, syntax("a \u{22BB} b")?);
    assert_eq!(syntax("a implies b")?, syntax("a \u{21D2} b")?);
    assert_eq!(syntax("a implies b")?, syntax("a \u{2192} b")?);
    assert_eq!(syntax("NOT a")?, syntax("\u{00AC} a")?);
    assert_eq!(syntax("NOT a")?, syntax("~ a")?);
    Ok(())
}

#[test]
fn the_symbols_the_grammar_dropped_are_refused() {
    // `767ce213` `SYM_NOT` no longer spells `!`, `SYM_EXISTS` is gone, and
    // `SYM_IFF` (`⇔`) is lexed but no `ElParser.g4` production reaches it.
    assert!(matches!(syntax("! a"), Err(ElError::Lex { at: 0, .. })));
    assert!(matches!(
        syntax("\u{25A1} a"),
        Err(ElError::Lex { at: 0, .. })
    ));
    assert!(matches!(syntax("a \u{21D4} b"), Err(ElError::Parse { .. })));
    // `exists` is an ordinary feature name now, so `exists a` leaves `a`.
    assert!(matches!(syntax("exists a"), Err(ElError::Parse { .. })));
    // `++` is `SYM_DOUBLE_PLUS`, which no production reaches.
    assert!(matches!(syntax("a ++ b"), Err(ElError::Parse { .. })));
}

#[test]
fn a_sign_belongs_to_a_numeric_or_duration_literal() -> Result<(), ElError> {
    // `integerValue : ( SYM_PLUS | SYM_MINUS )? ( INTEGER | SCI_INTEGER )`,
    // and likewise `realValue` and `durationValue`; `767ce213` has no unary
    // minus over any other operand.
    assert_eq!(syntax("-4")?, "-4");
    assert_eq!(syntax("+4")?, "4");
    assert_eq!(syntax("-2.5")?, "-2.5");
    assert_eq!(syntax("-P1D")?, "-P1D");
    assert_eq!(syntax("a - -4")?, "(subtract a -4)");
    assert!(matches!(syntax("-a"), Err(ElError::Parse { .. })));
    Ok(())
}

#[test]
fn the_numeric_literal_forms_read_their_values() -> Result<(), ElError> {
    // `master04-terminal_entities.adoc` §Literals: `5e09`, `22.5%` and
    // `6.023e23`; `PrimitiveTypesLexer.g4` adds the `x 10^n` suffix.
    assert_eq!(syntax("5e09")?, "5000000000");
    assert_eq!(syntax("22.5%")?, "0.225");
    assert_eq!(syntax("6.023e23")?, "602300000000000000000000");
    assert_eq!(syntax("5 x 10^3")?, "5000");
    assert_eq!(syntax("1.5 x 10^2")?, "150");
    // A negative exponent names no integer.
    assert!(matches!(syntax("5e-2"), Err(ElError::Parse { .. })));
    assert!(matches!(
        syntax("99999999999999999999"),
        Err(ElError::Parse { .. })
    ));
    Ok(())
}

#[test]
fn the_string_and_code_literal_forms_read() -> Result<(), ElError> {
    // `PrimitiveTypesLexer.g4` `STRING_LIT` takes no escapes.
    assert_eq!(
        syntax("\"\"\"a \"quoted\" \\n word\"\"\"")?,
        "a \"quoted\" \\n word"
    );
    // `master04-terminal_entities.adoc` §Literals `Terminology_code` rows.
    assert_eq!(syntax("#identifier")?, "#identifier");
    assert_eq!(syntax("#snomed_ct::389086002")?, "#snomed_ct::389086002");
    assert_eq!(
        syntax("#snomed_ct::389086002|Hypoxia|")?,
        "#snomed_ct::389086002|Hypoxia|"
    );
    assert_eq!(syntax("[snomed_ct::389086002]")?, "[snomed_ct::389086002]");
    assert_eq!(syntax("'x'")?, "x");
    Ok(())
}

#[test]
fn value_generators_scope_left_to_right() -> Result<(), ElError> {
    assert_eq!(syntax("a.b.c")?, "a.b.c");
    assert_eq!(syntax("f(x, y).g")?, "f(x,y).g");
    assert_eq!(syntax("Result.name")?, "Result.name");
    assert_eq!(syntax("$heart_rate.value")?, "$heart_rate.value");
    // `elScoper : ( typeId '.' )? ( elBareRef '.' )+`: a plain upper-case
    // name is the `elConstantId`, a generic or value-constrained `typeId` a
    // type, and a type scoper qualifies at least two references.
    assert_eq!(
        syntax("VALIDITY_KIND.disallowed = x")?,
        "(equal VALIDITY_KIND.disallowed x)"
    );
    assert_eq!(
        syntax("Hash<String,List<Integer>>.empty.count = 1")?,
        "(equal {Hash<String,List<Integer>>}.empty.count 1)"
    );
    assert_eq!(
        syntax("String\u{00AB}org.openehr.terms\u{00BB}.codes.count")?,
        "{String\u{00AB}org.openehr.terms\u{00BB}}.codes.count"
    );
    assert!(syntax("List<Real>.count").is_err());
    // `Max < 5` stays a comparison of a constant.
    assert_eq!(syntax("Max < 5")?, "(less_than Max 5)");
    // `elBareRef` has no `SYM_SELF`, so `Self` scopes nothing (LANG EL
    // `master04-terminal_entities.adoc` §Self: it "is not needed as a
    // qualifier").
    assert_eq!(syntax("Self")?, "Self");
    assert!(matches!(syntax("Self.name"), Err(ElError::Parse { .. })));
    // `elFunctionCall` takes `elLcId`, so an upper-case name is not called.
    assert!(matches!(
        syntax("Terminology (x)"),
        Err(ElError::Parse { .. })
    ));
    Ok(())
}

#[test]
fn keywords_the_grammar_admits_as_routine_names_are_called() -> Result<(), ElError> {
    // `elLcId` lists `for_all`, `there_exists`, `matches` and `assert`, so the
    // functional quantifier forms of `master05-expressions.adoc`
    // §Quantification Operators parse as calls.
    assert_eq!(
        syntax("items.for_all (is_valid)")?,
        "items.for_all(is_valid)"
    );
    assert_eq!(syntax("there_exists (x)")?, "there_exists(x)");
    assert_eq!(syntax("x.matches (y)")?, "x.matches(y)");
    assert_eq!(syntax("assert")?, "assert");
    Ok(())
}

#[test]
fn the_quantifiers_and_the_void_comparison_take_their_grammar_forms() -> Result<(), ElError> {
    // `elExprForAll : SYM_FOR_ALL elVariableId ':' elValueGenerator '¦'
    // elExpression` — the body separator is the BROKEN BAR.
    assert_eq!(
        syntax("for_all v : items \u{00A6} v.is_valid")?,
        "(for_all v items v.is_valid)"
    );
    assert_eq!(
        syntax("\u{2200} v : items \u{00A6} v > 140.0")?,
        "(for_all v items (greater_than v 140))"
    );
    assert_eq!(
        syntax("there_exists v : items \u{00A6} v.is_valid")?,
        "(there_exists v items v.is_valid)"
    );
    // `elExprVoidComparison : SYM_THERE_EXISTS elValueGenerator`, "Equivalent
    // of aaa != Void", is `EL_ATTACHED`.
    assert_eq!(syntax("\u{2203} uid")?, "(attached uid)");
    assert_eq!(syntax("there_exists a.b")?, "(attached a.b)");
    assert!(syntax("for_all items").is_err());
    Ok(())
}

#[test]
fn the_ternary_takes_simple_terminals_and_binds_loosest() -> Result<(), ElError> {
    // `elExprTernary : elExprImplies ( '?' elSimpleTerminal ':'
    // elSimpleTerminal )?`, the compact condition chain of
    // `master06-decision_tables.adoc` §Condition Chain.
    assert_eq!(syntax("expr1 ? 2 : 0")?, "(if expr1 2 0)");
    assert_eq!(
        syntax("age > 60 ? 1 : 0")?,
        "(if (greater_than age 60) 1 0)"
    );
    assert_eq!(
        syntax("a implies b ? #yes : x.y")?,
        "(if (implication a b) #yes x.y)"
    );
    // An operator expression is no `elSimpleTerminal`.
    assert!(syntax("a ? 1 + 2 : 0").is_err());
    assert!(syntax("a ? 'c' : 0").is_err());
    Ok(())
}

#[test]
fn a_bracketed_group_is_an_array_of_values_or_a_tuple() -> Result<(), ElError> {
    // `elExpression : elExprTernary | elTuple`: primitive values of one type
    // in brackets are the first alternative's `primitiveArray` (LANG EL
    // `master04-terminal_entities.adoc` §Literals, `Array<T>` `[val, val,
    // ...]`); any other group of two or more expressions is a tuple, "of
    // different types" in general.
    assert_eq!(syntax("[1, 2]")?, "array(1,2)");
    assert_eq!(syntax("[1]")?, "array(1)");
    assert_eq!(syntax("[]")?, "array()");
    assert_eq!(syntax("[1, \"x\"]")?, "[1,x]");
    assert_eq!(syntax("[a + 1, b ? 1 : 2]")?, "[(add a 1),(if b 1 2)]");
    assert_eq!(syntax("[1, 2] = c")?, "(equal array(1,2) c)");
    // A tuple is an `elExpression` alternative, never an operand.
    assert!(syntax("[a, b] = c").is_err());
    assert!(syntax("[a + 1]").is_err());
    // `[name]` is one `LOCAL_TERM_CODE_REF` token, not a one-item array.
    assert_eq!(syntax("[heart_rate] = c")?, "(equal [heart_rate] c)");
    Ok(())
}

#[test]
fn the_structured_literals_read_as_primitive_structures() -> Result<(), ElError> {
    // `PrimitiveValuesParser.g4` `primitiveStructure`, and LANG EL
    // `master04-terminal_entities.adoc` §Literals: `List<T>` `(val, ...)`,
    // `Set<T>` `{val, ...}`, `Map<K, V>` and the `Interval<T>` rows.
    assert_eq!(syntax("(1, 2, 3)")?, "list(1,2,3)");
    assert_eq!(syntax("()")?, "list()");
    // `elExprParen` is the first `elExprTerminal` alternative.
    assert_eq!(syntax("(1)")?, "1");
    assert_eq!(syntax("{\"a\", \"b\"}")?, "set(a,b)");
    assert_eq!(syntax("{}")?, "set()");
    assert_eq!(
        syntax("{[\"a\": 1, \"b\": (1, 2)]}")?,
        "map(a:1,b:list(1,2))"
    );
    assert_eq!(syntax("|1..5|")?, "[1..5]");
    assert_eq!(syntax("|>1..<5|")?, "(1..5)");
    assert_eq!(syntax("|<10|")?, "(*..10)");
    assert_eq!(syntax("|<=10|")?, "(*..10]");
    assert_eq!(syntax("|>20|")?, "(20..*)");
    assert_eq!(syntax("|\u{2265} 9|")?, "[9..*)");
    assert_eq!(syntax("|5|")?, "[5..5]");
    assert_eq!(syntax("|5 +/- 1|")?, "5+/-1");
    assert_eq!(syntax("|5 \u{00B1} 1|")?, "5+/-1");
    assert_eq!(syntax("|0.5..1.5|")?, "[0.5..1.5]");
    assert_eq!(syntax("|P1D..P2D|")?, "[P1D..P2D]");
    assert_eq!(syntax("|2004-01-01 \u{00B1} P1D|")?, "2004-01-01+/-P1D");
    assert_eq!(syntax("x = (1, 2)")?, "(equal x list(1,2))");
    Ok(())
}

#[test]
fn a_structure_holds_values_of_one_type() {
    // `primitiveValues` lists `stringValues`, `integerValues`, … one type each,
    // and each `*IntervalRange` bounds one type.
    for src in [
        "{1, \"a\"}",
        "|1..2.5|",
        "|<1..2|",
        "|5 +/- P1D|",
        "{[True: 1]}",
    ] {
        assert!(
            matches!(syntax(src), Err(ElError::Parse { .. })),
            "{src} is refused"
        );
    }
}

#[test]
fn matches_reads_its_value_range() -> Result<(), ElError> {
    // `elExprMatches : elValueGenerator SYM_MATCHES '{' primitiveObjectMatcher
    // '}'`, over the matchers of `Cadl2PrimitiveConstraintsParser.g4`.
    assert_eq!(
        syntax("x matches {|0..5|}")?,
        "(matches x intervals([0..5]))"
    );
    assert_eq!(
        syntax("x matches {|<0|, |>5|}")?,
        "(matches x intervals((*..0),(5..*)))"
    );
    assert_eq!(syntax("x matches {1, 2, 3}")?, "(matches x values(1,2,3))");
    assert_eq!(syntax("s is_in {\"a\", \"b\"}")?, "(matches s values(a,b))");
    assert_eq!(syntax("b matches {True}")?, "(matches b values(true))");
    // `master06-decision_tables.adoc` §Condition Chain: `staging ∈
    // {#stage_III, #stage_IV}`.
    assert_eq!(
        syntax("staging \u{2208} {#stage_III, #stage_IV}")?,
        "(matches staging values(#stage_III,#stage_IV))"
    );
    assert_eq!(syntax("c matches {[ac1]}")?, "(matches c values([ac1]))");
    assert_eq!(syntax("s matches {/a.*b/}")?, "(matches s regex(/a.*b/))");
    assert_eq!(syntax("s matches {^a|b^}")?, "(matches s regex(^a|b^))");
    assert_eq!(
        syntax("d matches {yyyy-mm-dd}")?,
        "(matches d pattern(yyyy-mm-dd))"
    );
    assert_eq!(
        syntax("t matches {hh:mm:ss}")?,
        "(matches t pattern(hh:mm:ss))"
    );
    assert_eq!(
        syntax("p matches {PYMD/|P1Y..P5Y|}")?,
        "(matches p pattern(PYMD/[P1Y..P5Y]))"
    );
    assert_eq!(
        syntax("x matches {1} and y")?,
        "(conjunction (matches x values(1)) y)"
    );
    Ok(())
}

#[test]
fn matches_refuses_what_its_matchers_do_not_reach() {
    for src in [
        // A character matcher, an assumed value, and mixed value types.
        "x matches {'c'}",
        "s matches {/a/; \"a\"}",
        "x matches {1, \"a\"}",
        "x matches {}",
        // The subject is an `elValueGenerator`.
        "5 matches {1}",
    ] {
        assert!(syntax(src).is_err(), "{src} is refused");
    }
}

#[test]
fn a_condition_table_reads_its_branches_in_order() -> Result<(), ElError> {
    // `dlConditionTable : SYM_WHEN BLOCK_DELIM ( dlConditionBranch ',' )+ (
    // dlConditionBranch | dlConditionDefaultBranch ) BLOCK_DELIM`, the
    // example of LANG EL `master06-decision_tables.adoc` §Condition Chain in
    // the `767ce213` spelling, with `----` rows as comments.
    let table = "when\n\
        =========================================================\n\
        er_positive and\n\
        her2_negative and\n\
        not ki67.in_range ([high]) -> #luminal_A,\n\
        ---------------------------------------------------------\n\
        er_positive and her2_positive -> #luminal_B_HER2_positive,\n\
        ---------------------------------------------------------\n\
        * -> #none\n\
        =========================================================\n";
    assert_eq!(
        syntax(table)?,
        "(when ((conjunction (conjunction er_positive her2_negative) (negation ki67.in_range([high]))) \
         #luminal_A) ((conjunction er_positive her2_positive) #luminal_B_HER2_positive) \
         (else #none))"
    );
    // No default branch.
    assert_eq!(
        syntax("when\n====\na -> 1,\nb -> 2\n====\n")?,
        "(when (a 1) (b 2))"
    );
    // `BLOCK_DELIM : '====' '='* EOL`: the end of the input is no line break,
    // so a closing delimiter without one does not close the table.
    for unclosed in [
        "when\n====\na -> 1,\nb -> 2\n====",
        "case x in\n====\n1: a,\n*: b\n=========",
    ] {
        assert!(syntax(unclosed).is_err(), "{unclosed:?}");
    }
    Ok(())
}

#[test]
fn a_case_table_reads_value_ranges_against_its_subject() -> Result<(), ElError> {
    // `master06-decision_tables.adoc` §Case Table, `|10..20|` for the text's
    // `|10 - 20|`, which `realInterval` does not spell.
    let table = "case gfr_range in\n\
        =================\n\
        |>20|:      1,\n\
        |10..20|:   0.75,\n\
        |<10|:      0.5\n\
        =================\n";
    assert_eq!(
        syntax(table)?,
        "(case gfr_range ((20..*) 1) ([10..20] 0.75) ((*..10) 0.5))"
    );
    // LANG BMM3 `master10-expressions.adoc` §Decision Tables: a case table
    // as an operand, keyed by terminology codes.
    assert_eq!(
        syntax("dose * case platelets.range in\n====\n#normal: 1,\n#low: 0.75\n====\n")?,
        "(multiply dose (case platelets.range (#normal 1) (#low 0.75)))"
    );
    // A default branch and a nested table.
    assert_eq!(
        syntax("case a in\n====\nTrue: case b in\n====\n1: x,\n*: y\n====\n,\n*: z\n====\n")?,
        "(case a (true (case b (1 x) (else y))) (else z))"
    );
    Ok(())
}

#[test]
fn a_decision_table_refuses_a_malformed_body() {
    for src in [
        // One branch, a missing delimiter, a default before the last row,
        // and the EL text's `choice in` spelling.
        "when\n====\n* -> 1\n====\n",
        "when\na -> 1,\n* -> 2\n====\n",
        "when\n====\n* -> 1,\na -> 2\n====\n",
        "choice in\n====\na: 1,\n*: 2\n====\n",
        "case x in\n====\nx + 1: 2,\n*: 3\n====\n",
    ] {
        assert!(syntax(src).is_err(), "{src:?} is refused");
    }
}

#[test]
fn a_ternary_takes_a_structured_literal() -> Result<(), ElError> {
    // `elSimpleTerminal` reaches `primitiveStructure`.
    assert_eq!(syntax("a ? (1, 2) : ()")?, "(if a list(1,2) list())");
    Ok(())
}

#[test]
fn comments_follow_the_el_lexer() -> Result<(), ElError> {
    // `767ce213` `ElLexer.g4`: `CMT_LINE : '||' ~[\r\n]*` and `BLOCK_ROW :
    // '----' '-'* EOL` are comments; `--` is `SYM_DOUBLE_MINUS`, which no
    // production reaches.
    assert_eq!(syntax("a || a comment\n+ b")?, "(add a b)");
    assert_eq!(syntax("a\n------\n+ b")?, "(add a b)");
    assert!(matches!(
        syntax("a -- a comment\n+ b"),
        Err(ElError::Lex { at: 2, .. })
    ));
    assert!(matches!(syntax("a ---- b"), Err(ElError::Lex { .. })));
    Ok(())
}

#[test]
fn the_el_reading_reserves_only_what_el_lexer_declares() -> Result<(), ElError> {
    // `existence`, `occurrences` and `infinity` are cADL constraint keywords;
    // in expression position they are ordinary feature names.
    assert_eq!(
        syntax("existence.lower >= 0 and occurrences.upper <= 1")?,
        "(conjunction (greater_than_or_equal existence.lower 0) \
         (less_than_or_equal occurrences.upper 1))"
    );
    // `Self`, `Result`, `case`, `when` and `assert` ARE declared there;
    // `choice` no longer is.
    assert_eq!(syntax("Self = Result")?, "(equal Self Result)");
    assert_eq!(syntax("choice")?, "choice");
    Ok(())
}

// ── the expression entry point ───────────────────────────────────────────

#[test]
fn the_entry_point_reads_arithmetic_expressions() -> Result<(), ElError> {
    // `LANG/docs/EL/master05-expressions.adoc` §Primitive Operators: "where
    // the expression `100 - 5` is encountered in EL, what is really invoked
    // is `{Integer}._subtract_()`".
    assert_eq!(syntax("100 - 5")?, "(subtract 100 5)");
    // `master02-overview.adoc` §Design Background: `total + 1`.
    assert_eq!(syntax("total + 1")?, "(add total 1)");
    assert_eq!(
        syntax("2 ^ 3 * 4 % 5 / 6")?,
        "(divide (modulo (multiply (exponent 2 3) 4) 5) 6)"
    );
    Ok(())
}

#[test]
fn the_entry_point_reads_relational_and_boolean_expressions() -> Result<(), ElError> {
    // `master05-expressions.adoc` §Primitive Operators, the example under the
    // operator tables, in both spellings.
    let words = syntax("systolic_bp > 140 AND (is_smoker OR is_hypertensive)")?;
    assert_eq!(
        words,
        "(conjunction (greater_than systolic_bp 140) (disjunction is_smoker is_hypertensive))"
    );
    assert_eq!(
        syntax("systolic_bp > 140 \u{2227} (is_smoker \u{2228} is_hypertensive)")?,
        words
    );
    // `master04-terminal_entities.adoc` §Constants.
    assert_eq!(
        syntax("Mph_to_kmh_factor = 1.6")?,
        "(equal Mph_to_kmh_factor 1.6)"
    );
    Ok(())
}

#[test]
fn the_entry_point_reads_terminals_and_function_calls() -> Result<(), ElError> {
    // `master04-terminal_entities.adoc` §Literals, §Qualified Referencing,
    // §Constants and §Function Calls.
    assert_eq!(syntax("\"this is a string\"")?, "this is a string");
    assert_eq!(syntax("2004-08-12")?, "2004-08-12");
    assert_eq!(
        syntax("2004-08-12T12:00:59+0100")?,
        "2004-08-12T12:00:59+0100"
    );
    assert_eq!(syntax("12:00:59")?, "12:00:59");
    assert_eq!(syntax("P2Y8M")?, "P2Y8M");
    assert_eq!(syntax("True")?, "true");
    assert_eq!(syntax("person1.name")?, "person1.name");
    assert_eq!(
        syntax("blood_pressure.history.events.data.systolic")?,
        "blood_pressure.history.events.data.systolic"
    );
    assert_eq!(
        syntax("Safe_glucose_limits.has (3.5)")?,
        "Safe_glucose_limits.has(3.5)"
    );
    assert_eq!(
        syntax("tnm_major_number (tnm_t)")?,
        "tnm_major_number(tnm_t)"
    );
    assert_eq!(
        syntax("tnm_major_number (\"Tis\")")?,
        "tnm_major_number(Tis)"
    );
    // "In EL, this may be called with or without parentheses, e.g. `age` or
    // `age()`."
    assert_eq!(syntax("age")?, "age");
    assert_eq!(syntax("age()")?, "age()");
    Ok(())
}

#[test]
fn empty_and_trailing_input_are_typed_errors() {
    for src in ["", "   ", "|| only a comment"] {
        let error = syntax(src).expect_err("empty input has no expression");
        assert!(
            matches!(error, ElError::Parse { .. }),
            "empty input {src:?}: expected a Parse error, got {error}"
        );
    }
    let error = syntax("a + b c").expect_err("trailing input is refused");
    assert!(
        matches!(error, ElError::Parse { at: 6, .. }),
        "expected a Parse error at the trailing token, got {error}"
    );
}

#[test]
fn nesting_past_the_bound_is_a_typed_refusal() {
    let limit = openehr_lang::nesting::MAX_NESTING_DEPTH;
    // The parser recurses to the bound before refusing, so the walk runs on
    // a stack sized for the bound, as the CDR's engine thread is.
    let walk = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            let deep = format!("{}a{}", "(".repeat(limit + 1), ")".repeat(limit + 1));
            let error = syntax(&deep).expect_err("nesting past the bound is refused");
            assert!(
                matches!(error, ElError::NestingTooDeep { limit: l, .. } if l == limit),
                "expected NestingTooDeep, got {error}"
            );
            let nots = format!("{}a{}", "not (".repeat(limit + 1), ")".repeat(limit + 1));
            assert!(matches!(syntax(&nots), Err(ElError::NestingTooDeep { .. })));
            let powers = format!("a{}", " ^ a".repeat(limit + 1));
            assert!(matches!(
                syntax(&powers),
                Err(ElError::NestingTooDeep { .. })
            ));
            let shallow = format!("{}a{}", "(".repeat(100), ")".repeat(100));
            assert_eq!(syntax(&shallow).ok().as_deref(), Some("a"));
        });
    walk.expect("the walk thread spawns")
        .join()
        .expect("the walk thread completes");
}

// ── the materialisation ──────────────────────────────────────────────────

/// A self-contained schema whose invariants exercise each resolution branch.
const ASSERTION_SCHEMA: &str = r#"
    bmm_version = <"2.4">
    rm_publisher = <"test">
    schema_name = <"assertions">
    rm_release = <"1.0.0">
    packages = <
        ["org.test"] = <
            name = <"org.test">
            classes = <"Integer", "Boolean", "String", "THING">
        >
    >
    primitive_types = <
        ["Integer"] = < name = <"Integer"> >
        ["Boolean"] = < name = <"Boolean"> >
        ["String"] = < name = <"String"> >
    >
    class_definitions = <
        ["THING"] = <
            name = <"THING">
            properties = <
                ["size"] = (P_BMM_SINGLE_PROPERTY) < name = <"size"> type = <"Integer"> >
            >
            constants = <
                ["Max_size"] = < name = <"Max_size"> type = <"Integer"> value = <"10"> >
            >
            functions = <
                ["is_valid"] = <
                    name = <"is_valid">
                    result = < type = <"Boolean"> >
                    post_conditions = <["Post"] = <"Result = True">>
                >
            >
            invariants = <
                ["Size_valid"] = <"size >= 0 and size <= Max_size">
                ["Called"] = <"is_valid ()">
                ["Unknown_name"] = <"Nowhere_constant = 1">
            >
        >
    >
"#;

fn assertions_model() -> Result<
    (
        openehr_lang::v1_1::bmm3::core::model::bmm_model::BmmModel,
        Vec<PBmmValidityFinding>,
    ),
    PBmmReadError,
> {
    create_bmm3_model_reporting(&read_schema(ASSERTION_SCHEMA)?)
}

#[test]
fn class_invariants_materialise_as_bmm_assertions() -> Result<(), PBmmReadError> {
    let (model, _) = assertions_model()?;
    let class = model
        .class_definitions
        .as_ref()
        .and_then(|map| map.get("THING"))
        .expect("THING is defined");
    let BmmClass::BmmSimpleClass(BmmSimpleClass::BmmSimpleClass(data)) = class else {
        panic!("THING is a plain simple class");
    };
    let invariants = data
        .invariants
        .as_ref()
        .expect("two invariants materialise");
    let tags: Vec<&str> = invariants.iter().filter_map(|a| a.tag.as_deref()).collect();
    assert_eq!(tags, vec!["Called", "Size_valid"]);
    Ok(())
}

#[test]
fn a_bare_name_resolves_to_the_meta_type_its_declaration_gives() -> Result<(), PBmmReadError> {
    let (model, _) = assertions_model()?;
    let class = model
        .class_definitions
        .as_ref()
        .and_then(|map| map.get("THING"))
        .expect("THING is defined");
    let BmmClass::BmmSimpleClass(BmmSimpleClass::BmmSimpleClass(data)) = class else {
        panic!("THING is a plain simple class");
    };
    let invariants = data.invariants.as_ref().expect("invariants materialise");
    let size_valid = invariants
        .iter()
        .find(|a| a.tag.as_deref() == Some("Size_valid"))
        .expect("Size_valid materialises");
    // `size >= 0 and size <= Max_size`
    let ElExpression::ElBinaryOperator(conjunction) = &*size_valid.expression.base_expression
    else {
        panic!("the top node is the `and`");
    };
    assert_eq!(conjunction.call.name, "conjunction");
    let ElExpression::ElBinaryOperator(left) = &*conjunction.left_operand else {
        panic!("the left operand is a comparison");
    };
    assert_eq!(left.call.name, "greater_than_or_equal");
    assert!(
        matches!(&*left.left_operand, ElExpression::ElPropertyRef(p) if p.name == "size"),
        "a declared property resolves to EL_PROPERTY_REF"
    );
    assert!(
        matches!(&*left.right_operand, ElExpression::ElLiteral(_)),
        "an integer literal resolves to EL_LITERAL"
    );
    let ElExpression::ElBinaryOperator(right) = &*conjunction.right_operand else {
        panic!("the right operand is a comparison");
    };
    assert!(
        matches!(&*right.right_operand, ElExpression::ElStaticRef(s) if s.name == "Max_size"),
        "a declared constant resolves to EL_STATIC_REF"
    );
    // `is_valid ()` — an unscoped call resolves against the owning class,
    // which `Self` would name (`master04-terminal_entities.adoc` §Self: it
    // "is not needed as a qualifier", and `elBareRef` cannot scope with it).
    let called = invariants
        .iter()
        .find(|a| a.tag.as_deref() == Some("Called"))
        .expect("Called materialises");
    let ElExpression::ElFunctionCall(call) = &*called.expression.base_expression else {
        panic!("the node is a function call");
    };
    assert_eq!(call.name, "is_valid");
    assert!(
        call.agent.definition.is_some(),
        "the declared function resolves"
    );
    assert!(call.scoper.is_none(), "the owning class scopes the call");
    Ok(())
}

#[test]
fn an_unresolvable_name_is_a_collected_finding_not_a_refusal() -> Result<(), PBmmReadError> {
    let (_model, findings) = assertions_model()?;
    let rows: Vec<&PBmmValidityFinding> = findings.iter().collect();
    assert_eq!(
        rows.len(),
        1,
        "exactly one assertion does not materialise: {rows:?}"
    );
    let PBmmValidityFinding::AssertionNotMaterialised {
        class, kind, tag, ..
    } = rows[0]
    else {
        panic!("the finding is an unmaterialised assertion");
    };
    assert_eq!(class, "THING");
    assert_eq!(*kind, AssertionKind::Invariant);
    assert_eq!(tag, "Unknown_name");
    Ok(())
}

#[test]
fn a_routine_post_condition_resolves_result() -> Result<(), PBmmReadError> {
    let (model, _) = assertions_model()?;
    let class = model
        .class_definitions
        .as_ref()
        .and_then(|map| map.get("THING"))
        .expect("THING is defined");
    let BmmClass::BmmSimpleClass(BmmSimpleClass::BmmSimpleClass(data)) = class else {
        panic!("THING is a plain simple class");
    };
    let function = data
        .functions
        .as_ref()
        .and_then(|map| map.get("is_valid"))
        .expect("is_valid is declared");
    let post = function
        .post_conditions
        .as_ref()
        .expect("the post-condition materialises");
    assert_eq!(post.len(), 1);
    let ElExpression::ElBinaryOperator(equality) = &*post[0].expression.base_expression else {
        panic!("the node is `Result = True`");
    };
    assert!(
        matches!(&*equality.left_operand, ElExpression::ElWritableVariable(v) if v.name == "Result"),
        "Result resolves to EL_WRITABLE_VARIABLE over the routine's result type"
    );
    Ok(())
}
