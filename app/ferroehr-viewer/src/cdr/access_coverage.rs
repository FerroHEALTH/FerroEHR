// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a directive of a record's `EHR_ACCESS` can cover by the meaning of
//! the data, and how much of one record it covers now.
//!
//! A category is one of the CDR's category map in force
//! (`GET {extensions}access/categories`), and a sensitivity one the
//! controller's `ACCESS_POLICY` classifies data by
//! (`GET {extensions}admin/access_policy`).
//! `POST {extensions}ehr/{ehr_id}/ehr_access/coverage` counts the
//! compositions data scopes cover, with the access evaluator's own predicate.
//! All three are the CDR's own extensions.

use std::collections::{BTreeMap, BTreeSet};

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request};
use openehr_rm::draft::access_control::access_control::access_data_scope::AccessDataScope;
use openehr_rm::draft::access_control::access_control::access_policy::AccessPolicy;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::parties::text_of;
use crate::cdr::{Cdr, CdrError, Credential, decode};

/// A code of a code system.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DataCode {
    /// The code system.
    pub system: String,
    /// The code.
    pub code: String,
}

impl std::fmt::Display for DataCode {
    /// Writes `{system}|{code}`, the form the CDR's category register has.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}|{}", self.system, self.code)
    }
}

/// A category of data of the map in force.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Category {
    /// Its code system.
    pub system: String,
    /// Its code.
    pub code: String,
    /// The CDR's templates whose documents are of the category.
    pub stored_templates: Vec<String>,
}

/// The category map in force, as far as the form needs it.
#[derive(Deserialize)]
struct CategoryMap {
    /// Its categories.
    categories: Vec<Category>,
}

/// The data scopes a coverage read counts.
#[derive(Serialize)]
struct Asked<'a> {
    /// The scopes, in the order the counts come back in.
    scopes: &'a [AccessDataScope],
}

/// What a coverage read answers, as far as the form needs it.
#[derive(Deserialize)]
struct Counted {
    /// The compositions each scope covers alone.
    each: Vec<u64>,
}

impl Cdr {
    /// Reads the categories of data a directive can name.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn data_categories(
        &self,
        credential: &Credential,
    ) -> Result<Vec<Category>, CdrError> {
        let request = Request::new(Method::GET, String::from("/access/categories"));
        let map: CategoryMap = decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )?;
        Ok(map.categories)
    }

    /// Reads the sensitivities the access policy in force classifies data by,
    /// each with the names of its classifications; none when no policy is
    /// committed or the user may not read it.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any other answer but `200`, and the
    /// errors of the call.
    pub async fn data_sensitivities(
        &self,
        credential: &Credential,
    ) -> Result<BTreeMap<DataCode, BTreeSet<String>>, CdrError> {
        let request = Request::new(Method::GET, String::from("/admin/access_policy"));
        let answer = match self
            .answer(&self.extensions, request, credential, StatusCode::OK)
            .await
        {
            Ok(answer) => answer,
            // NOTE: our own design, the policy is the administrator's to read: a gate-keeper, or a
            // CDR without a policy or its admin API, has no sensitivity to offer.
            Err(error)
                if matches!(
                    error.refused(),
                    Some(
                        StatusCode::FORBIDDEN
                            | StatusCode::NOT_FOUND
                            | StatusCode::METHOD_NOT_ALLOWED
                    )
                ) =>
            {
                return Ok(BTreeMap::new());
            }
            Err(error) => return Err(error),
        };
        let policy: AccessPolicy = decode(&answer)?;
        let mut sensitivities: BTreeMap<DataCode, BTreeSet<String>> = BTreeMap::new();
        for classification in policy.classifications.iter().flat_map(|list| list.iter()) {
            for term in classification
                .sensitivities
                .iter()
                .flat_map(|list| list.iter())
            {
                sensitivities
                    .entry(DataCode {
                        system: term.defining_code.terminology_id.value.clone(),
                        code: term.defining_code.code_string.clone(),
                    })
                    .or_default()
                    .insert(text_of(&classification.name).to_owned());
            }
        }
        Ok(sensitivities)
    }

    /// Counts how many compositions of the EHR `ehr_id` each of `scopes`
    /// covers now, in their order.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `404` of a
    /// user who may not read the settings among them, [`CdrError::Shape`] for
    /// an answer without a count per scope, and the errors of the call.
    pub async fn access_coverage(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        scopes: &[AccessDataScope],
    ) -> Result<Vec<u64>, CdrError> {
        let mut request = Request::new(Method::POST, format!("/ehr/{ehr_id}/ehr_access/coverage"));
        request
            .json_body(&Asked { scopes }, None)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        let counted: Counted = decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )?;
        if counted.each.len() == scopes.len() {
            Ok(counted.each)
        } else {
            Err(CdrError::Shape)
        }
    }
}
