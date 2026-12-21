// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An ad hoc AQL query (ITS-REST 1.1.0 Query API, `POST {api}query/aql`).
//!
//! Every AQL text the viewer runs is a constant of the module that reads it,
//! and every value it compares is a query parameter, so no user input
//! reaches a query's text.

use std::collections::BTreeMap;

use http::Method;
use openehr_its::rest::client::{ClientError, Request};
use openehr_its::rest::generated::query::ResultSet;

use crate::cdr::{Cdr, CdrError, Credential};

/// The body of an ad hoc query: its AQL and the values of its parameters.
#[derive(serde::Serialize)]
struct Adhoc<'a, K> {
    q: &'a str,
    query_parameters: &'a BTreeMap<K, String>,
}

impl Cdr {
    /// Runs `aql` with `parameters` and answers its result set.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn query<K: serde::Serialize>(
        &self,
        credential: &Credential,
        aql: &str,
        parameters: &BTreeMap<K, String>,
    ) -> Result<ResultSet, CdrError> {
        let mut request = Request::new(Method::POST, String::from("/query/aql"));
        request
            .json_body(
                &Adhoc {
                    q: aql,
                    query_parameters: parameters,
                },
                None,
            )
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.send(request, credential).await
    }
}

/// `text` with the wildcards and the escape of an AQL `LIKE` pattern escaped
/// (AQL 1.1, the `LIKE` operator: `*` and `?` match, `\` escapes).
#[must_use]
pub fn like_literal(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        if matches!(character, '*' | '?' | '\\') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::like_literal;

    #[test]
    fn a_name_keeps_its_wildcards_literal() {
        assert_eq!(like_literal(r"a*b?c\"), r"a\*b\?c\\");
    }
}
