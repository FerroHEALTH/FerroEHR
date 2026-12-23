// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Browsing the terminology server: a text search of a code system, one
//! concept with its parents and children, and the value sets it holds. Each
//! read is one call.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ferrobridge_term::error::Error;
use ferrobridge_term::outcome::{ExpandOutcome, Expanded, ExpansionContains, LookupOutcome};
use ferrobridge_term::request::{
    Expansion, Include, InlineValueSet, ValueSetSearch, ValueSetSource,
};
use http::StatusCode;
use url::Url;

use super::FhirTerminologyProvider;
// NOTE: our own design (#5774), a request keeps no connection while the server answers.
use crate::db::acquire::handoff;
use crate::error::{ErrorChain, ServiceError};
use crate::service::terminology::browse::{
    CURSOR_REFUSED, Concept, ConceptPage, Designation, FoundConcept, ListedValueSet, Neighbour,
    ValueSetPage,
};

/// The resource a value set page is a search of.
const VALUE_SET: &str = "ValueSet";

/// The properties a concept is read with.
///
/// FHIR R4B defines all three for every code system
/// (<https://hl7.org/fhir/R4B/codesystem-operation-lookup.html>, `property`).
const PROPERTIES: [&str; 3] = ["designation", PARENT, CHILD];

/// The property that names a concept directly above.
const PARENT: &str = "parent";

/// The property that names a concept directly below.
const CHILD: &str = "child";

impl FhirTerminologyProvider {
    /// `ValueSet/$expand` over every code of `system` with a `filter`, the
    /// value set sent with the request, so no URL of an implicit value set is
    /// needed.
    ///
    /// # Errors
    ///
    /// `NotFound` for a code system the server does not know, a precondition
    /// refusal for an `offset` FHIR cannot carry, a fault otherwise.
    pub async fn search_concepts(
        &self,
        system: &str,
        filter: &str,
        offset: u64,
        size: u32,
    ) -> Result<ConceptPage, ServiceError> {
        let mut asked = Expansion::of(ValueSetSource::Inline(InlineValueSet {
            include: vec![Include {
                system: system.to_owned(),
                version: None,
                filters: Vec::new(),
            }],
        }));
        asked.filter = Some(filter.to_owned());
        asked.count = Some(size);
        // NOTE: FHIR R4B datatypes.html#integer: `offset` is a signed 32-bit integer.
        asked.offset = Some(
            i32::try_from(offset)
                .map_err(|source| ServiceError::bad_request("`offset` is too large", source))?
                .unsigned_abs(),
        );
        let expanded = self
            .expanded(&asked)
            .await?
            .ok_or_else(|| self.not_found("terminology", system))?;
        let mut concepts = Vec::new();
        flatten(&expanded.contains, &mut concepts);
        Ok(ConceptPage {
            terminology_id: system.to_owned(),
            total: total(&expanded),
            offset,
            concepts,
        })
    }

    /// `CodeSystem/$lookup` of `code` with its designations, parents and
    /// children.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown code or code system, a fault otherwise, a
    /// parent or child without a code among them.
    pub async fn concept(&self, system: &str, code: &str) -> Result<Concept, ServiceError> {
        let answer = handoff(self.wire.lookup_properties(system, code, None, &PROPERTIES)).await;
        let (display, designations, properties) = match answer {
            Ok(LookupOutcome::Found {
                display,
                designations,
                properties,
                ..
            }) => (display, designations, properties),
            Ok(LookupOutcome::NotFound { .. }) => return Err(self.not_found("term", code)),
            Ok(_) => return Err(self.unknown_outcome(ferrobridge_term::LOOKUP)),
            Err(e) => {
                self.absence_or_fault(ferrobridge_term::LOOKUP, &e)?;
                return Err(self.not_found("term", code));
            }
        };
        let named = |name: &str| {
            properties
                .iter()
                .filter(|property| property.code == name)
                .map(|property| {
                    // NOTE: FHIR R4B codesystem-concept-properties: `parent` and `child` are of
                    // type code, so a value without a text form is a defective answer.
                    let code = property
                        .value
                        .as_ref()
                        .and_then(|value| value.as_str())
                        .ok_or_else(|| {
                            self.provider_fault(
                                ferrobridge_term::LOOKUP,
                                &format_args!("a `{name}` property without a code"),
                            )
                        })?;
                    Ok(Neighbour {
                        code: code.to_owned(),
                        text: property.description.clone(),
                    })
                })
                .collect::<Result<Vec<_>, ServiceError>>()
        };
        Ok(Concept {
            terminology_id: system.to_owned(),
            code: code.to_owned(),
            text: Some(display),
            parents: named(PARENT)?,
            children: named(CHILD)?,
            designations: designations
                .into_iter()
                .map(|designation| Designation {
                    language: designation.language,
                    usage: designation
                        .usage
                        .and_then(|usage| usage.display.or(usage.code)),
                    text: designation.value,
                })
                .collect(),
        })
    }

    /// The `ValueSet` search by `title`, or the page `cursor` continues it
    /// at.
    ///
    /// # Errors
    ///
    /// A precondition refusal for a `cursor` no page gave or one the server no
    /// longer answers, a fault otherwise.
    pub async fn value_sets(
        &self,
        title: Option<&str>,
        size: u32,
        cursor: Option<&str>,
    ) -> Result<ValueSetPage, ServiceError> {
        let answer = if let Some(cursor) = cursor {
            let next = self.link(cursor)?;
            handoff(self.wire.value_sets_at(&next)).await
        } else {
            let mut search = ValueSetSearch::default().with_count(size);
            if let Some(title) = title {
                search = search.with_title(title);
            }
            handoff(self.wire.value_sets(&search)).await
        };
        let page = answer.map_err(|e| match &e {
            // NOTE: FHIR R4B http.html#paging: a server may let its page links expire, so a
            // refused one is the caller's to ask again from the first page.
            Error::Refused { upstream, .. }
                if cursor.is_some()
                    && (upstream.status() == StatusCode::BAD_REQUEST
                        || upstream.status() == StatusCode::NOT_FOUND
                        || upstream.status() == StatusCode::GONE) =>
            {
                ServiceError::precondition(CURSOR_REFUSED)
            }
            _ => self.provider_fault(ferrobridge_term::VALUE_SET_SEARCH, &ErrorChain::new(&e)),
        })?;
        Ok(ValueSetPage {
            total: page.total.map(u64::from),
            cursor: page.next.as_ref().map(cursor_of),
            value_sets: page
                .value_sets
                .into_iter()
                // NOTE: FHIR R4B valueset.html: `url` is 0..1, and a value set without one
                // cannot be asked for by the routes that take its id.
                .filter_map(|set| {
                    Some(ListedValueSet {
                        value_set_id: set.url?,
                        title: set.title.or(set.name),
                        version: set.version,
                        status: Some(set.status),
                    })
                })
                .collect(),
        })
    }

    /// The `total` of `ValueSet/$expand` with a `count` of `0`, which asks for
    /// the size of the expansion alone
    /// (<https://hl7.org/fhir/R4B/valueset-operation-expand.html>, `count`).
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown value set, a fault otherwise.
    pub async fn value_set_count(&self, value_set_url: &str) -> Result<Option<u64>, ServiceError> {
        let mut asked = Expansion::new(value_set_url);
        asked.count = Some(0);
        self.expanded(&asked)
            .await?
            .map(|expanded| total(&expanded))
            .ok_or_else(|| self.not_found("value set", value_set_url))
    }

    /// The expansion `asked` names, `None` when the server does not know the
    /// value set or the code system.
    async fn expanded(&self, asked: &Expansion) -> Result<Option<Expanded>, ServiceError> {
        match handoff(self.wire.expand(asked)).await {
            Ok(ExpandOutcome::Expanded(expanded)) => Ok(Some(expanded)),
            Ok(ExpandOutcome::NotFound { .. }) => Ok(None),
            Ok(_) => Err(self.unknown_outcome(ferrobridge_term::EXPAND)),
            Err(e) => self
                .absence_or_fault(ferrobridge_term::EXPAND, &e)
                .map(|_absence| None),
        }
    }

    /// The fault of an outcome this client does not know.
    fn unknown_outcome(&self, operation: &str) -> ServiceError {
        self.provider_fault(
            operation,
            &format_args!("an outcome this client does not know"),
        )
    }

    /// The page link `cursor` stands for, below the configured server. A
    /// forged one reaches no more than a search of the value sets.
    fn link(&self, cursor: &str) -> Result<Url, ServiceError> {
        let refused = || ServiceError::precondition(CURSOR_REFUSED);
        let bytes = URL_SAFE_NO_PAD
            .decode(cursor)
            .map_err(|source| ServiceError::bad_request(CURSOR_REFUSED, source))?;
        let text = String::from_utf8(bytes)
            .map_err(|source| ServiceError::bad_request(CURSOR_REFUSED, source))?;
        let (resource, query) = text.split_once('?').ok_or_else(refused)?;
        let mut link = self.base.clone();
        match resource {
            "" => {}
            VALUE_SET => {
                let path = format!("{}/{VALUE_SET}", link.path().trim_end_matches('/'));
                link.set_path(&path);
            }
            _ => return Err(refused()),
        }
        link.set_query(Some(query));
        Ok(link)
    }
}

/// The cursor that stands for the server's page link `next`: its query and
/// whether it is of the search or of the base, never the server's address,
/// which is the deployment's own configuration.
fn cursor_of(next: &Url) -> String {
    let resource = if next.path().trim_end_matches('/').ends_with("/ValueSet") {
        VALUE_SET
    } else {
        ""
    };
    URL_SAFE_NO_PAD.encode(format!("{resource}?{}", next.query().unwrap_or_default()))
}

/// The size of the whole expansion, `None` when the server does not say.
fn total(expanded: &Expanded) -> Option<u64> {
    // NOTE: FHIR R4B valueset-definitions.html#ValueSet.expansion.total: 0..1 integer, so
    // an absent or a negative one states no size.
    expanded.total.and_then(|total| u64::try_from(total).ok())
}

/// The members of `contains` that have a code, each before the ones it nests.
fn flatten(contains: &[ExpansionContains], out: &mut Vec<FoundConcept>) {
    for member in contains {
        if let Some(code) = &member.code {
            out.push(FoundConcept {
                code: code.clone(),
                text: member.display.clone(),
                inactive: member.inactive,
            });
        }
        flatten(&member.contains, out);
    }
}
