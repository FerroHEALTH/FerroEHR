// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result set as CSV (RFC 4180): a header line of the column names, then a
//! line per row, each ending in CRLF.

use std::borrow::Cow;

use openehr_its::rest::generated::query::ResultSet;

/// The rows of `set` as CSV.
///
/// Text is written as it is, a number and a truth value as JSON writes them,
/// an absent value as nothing and any other value as its JSON. Text a
/// spreadsheet would run as a formula gets a `'` before it, so the CSV of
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
                match cell.as_str() {
                    Some(held) => text(Cow::Borrowed(held)),
                    None => quoted(Cow::Owned(cell.to_string())),
                }
            }),
        );
    }
    written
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

    #[test]
    fn a_result_without_rows_is_its_header() {
        let set = r#"{"q":"","columns":[{"name":"name"}],"rows":[]}"#;
        assert_eq!(written(set), "name\r\n");
    }
}
