// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result set as CSV (RFC 4180): a header line of the column names, then a
//! line per row, each ending in CRLF.

use std::borrow::Cow;

use openehr_its::json::from_canonical_json;
use openehr_its::rest::generated::query::ResultSet;
use openehr_rm::v1_2::data_types::basic::data_value::DataValue;

use crate::views::party::value_text;

/// The rows of `set` as CSV.
///
/// Text is written as it is, a number and a truth value as JSON writes them,
/// an absent value as nothing, a whole measured value as the pages write it,
/// such as `< 5 mg/L`, and any other value as its JSON. Text a spreadsheet
/// would run as a formula gets a `'` before it, so the CSV of
/// such a cell differs from the CDR's; its JSON result set never does.
#[must_use]
pub fn csv(set: &ResultSet) -> String {
    let mut written = String::new();
    let names = set.columns.iter().flatten();
    line(
        &mut written,
        names.map(|column| text(Cow::Borrowed(column.name.as_str()))),
    );
    for row in &set.rows {
        line(
            &mut written,
            row.iter().map(|cell| {
                if cell.is_null() {
                    return Cow::Borrowed("");
                }
                if let Some(held) = cell.as_str() {
                    return text(Cow::Borrowed(held));
                }
                let json = cell.to_string();
                match measured(&json) {
                    Some(written) => text(Cow::Owned(written)),
                    None => quoted(Cow::Owned(json)),
                }
            }),
        );
    }
    written
}

/// The whole measured value `json` holds, as `< 5 mg/L`.
///
/// It keeps the bound (`DV_QUANTIFIED.magnitude_status`, RM 1.2.0) and the
/// unit, denominator or symbol. `None` is anything else, which the file keeps
/// as its JSON.
fn measured(json: &str) -> Option<String> {
    if !json.starts_with('{') {
        return None;
    }
    // NOTE: our own design, an object that is no data value is legitimately none of these, and the
    // file then holds its whole JSON.
    let value = from_canonical_json::<DataValue>(json).ok()?;
    match value {
        DataValue::DvQuantity(_)
        | DataValue::DvCount(_)
        | DataValue::DvProportion(_)
        | DataValue::DvOrdinal(_)
        | DataValue::DvScale(_) => value_text(&value),
        _ => None,
    }
}

/// Appends `fields` to `written` as one line.
fn line<'a>(written: &mut String, fields: impl Iterator<Item = Cow<'a, str>>) {
    for (index, field) in fields.enumerate() {
        if index > 0 {
            written.push(',');
        }
        written.push_str(&field);
    }
    written.push_str("\r\n");
}

/// The text `held` as a field no spreadsheet runs.
// NOTE: OWASP "CSV Injection": a cell that starts with one of these characters is a formula to a
// spreadsheet, and a record's text comes from anyone who may write one.
fn text(held: Cow<'_, str>) -> Cow<'_, str> {
    if held.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        return quoted(Cow::Owned(format!("'{held}")));
    }
    quoted(held)
}

/// `field` in quotes where RFC 4180 §2 asks for them.
fn quoted(field: Cow<'_, str>) -> Cow<'_, str> {
    if field.contains([',', '"', '\r', '\n']) {
        return Cow::Owned(format!("\"{}\"", field.replace('"', "\"\"")));
    }
    field
}

#[cfg(test)]
mod tests {
    use openehr_its::rest::generated::query::ResultSet;

    use super::csv;

    fn written(set: &str) -> String {
        csv(&serde_json::from_str::<ResultSet>(set).expect("a result set"))
    }

    #[test]
    fn each_row_is_a_line_under_the_column_names() {
        let set = r##"{"q":"","columns":[{"name":"name","path":"/a"},{"name":"#1"}],
            "rows":[["Example",104],["Zoë",null],[true,{"a":1}]]}"##;
        assert_eq!(
            written(set),
            "name,#1\r\nExample,104\r\nZoë,\r\ntrue,\"{\"\"a\"\":1}\"\r\n"
        );
    }

    #[test]
    fn a_comma_a_quote_and_a_line_break_stay_in_their_field() {
        let set = r#"{"q":"","columns":[{"name":"note"}],
            "rows":[["a, b"],["the \"left\" side"],["one\ntwo"]]}"#;
        assert_eq!(
            written(set),
            "note\r\n\"a, b\"\r\n\"the \"\"left\"\" side\"\r\n\"one\ntwo\"\r\n"
        );
    }

    #[test]
    fn text_a_spreadsheet_would_run_is_text_and_a_negative_number_stays_one() {
        let set = r#"{"q":"","columns":[{"name":"note"}],
            "rows":[["=1+1"],["@sum"],["-"],[-2.5]]}"#;
        assert_eq!(written(set), "note\r\n'=1+1\r\n'@sum\r\n'-\r\n-2.5\r\n");
    }

    /// The one cell of a result that holds `value` whole.
    fn cell(value: &str) -> String {
        let set = format!(r#"{{"q":"","columns":[{{"name":"v"}}],"rows":[[{value}]]}}"#);
        let written = written(&set);
        written
            .strip_prefix("v\r\n")
            .and_then(|rest| rest.strip_suffix("\r\n"))
            .expect("one line under the header")
            .to_owned()
    }

    #[test]
    fn a_whole_quantity_has_its_bound_and_its_unit() {
        assert_eq!(
            cell(
                r#"{"_type":"DV_QUANTITY","magnitude_status":"<","magnitude":5.0,"units":"mg/L"}"#
            ),
            "< 5 mg/L"
        );
        assert_eq!(
            cell(r#"{"_type":"DV_QUANTITY","magnitude":37.2,"units":"Cel"}"#),
            "37.2 Cel"
        );
    }

    #[test]
    fn a_whole_count_has_its_bound() {
        assert_eq!(
            cell(r#"{"_type":"DV_COUNT","magnitude_status":">=","magnitude":3}"#),
            ">= 3"
        );
    }

    #[test]
    fn a_whole_proportion_has_its_bound_and_its_denominator() {
        assert_eq!(
            cell(
                r#"{"_type":"DV_PROPORTION","magnitude_status":"<","numerator":1.0,"denominator":128.0,"type":0}"#
            ),
            "< 1/128"
        );
    }

    #[test]
    fn a_whole_ordinal_has_its_symbol() {
        assert_eq!(
            cell(
                r#"{"_type":"DV_ORDINAL","value":2,"symbol":{"_type":"DV_CODED_TEXT","value":"Moderate","defining_code":{"_type":"CODE_PHRASE","terminology_id":{"_type":"TERMINOLOGY_ID","value":"local"},"code_string":"at0007"}}}"#
            ),
            "2 Moderate"
        );
    }

    #[test]
    fn a_magnitude_alone_stays_the_number_the_query_selected() {
        assert_eq!(cell("5.5"), "5.5");
    }

    #[test]
    fn another_whole_value_keeps_its_json() {
        assert_eq!(
            cell(r#"{"_type":"DV_URI","value":"https://example.org"}"#),
            r#""{""_type"":""DV_URI"",""value"":""https://example.org""}""#
        );
    }

    #[test]
    fn a_result_without_rows_is_its_header() {
        let set = r#"{"q":"","columns":[{"name":"name"}],"rows":[]}"#;
        assert_eq!(written(set), "name\r\n");
    }
}
