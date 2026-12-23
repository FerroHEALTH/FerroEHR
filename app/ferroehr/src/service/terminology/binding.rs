// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Commit-time resolution of archetype constraint bindings, the ac-code value
//! sets a template binds to an external terminology query.
//!
//! BASE `docs/architecture_overview/master12-terminology.adoc` §"Binding
//! Terminology Value-sets to Archetypes" defines an ac-code bound to queries
//! against one or more external terminologies, the query itself living in a
//! terminology query server rather than in the archetype; AOM 1.4
//! `AM/docs/AOM1.4/master04-constraint_model_package.adoc` §Reference Objects
//! says the same from the constraint-model side. AOM2
//! `AM/docs/AOM2/master08-validation.adoc` §Terminology places binding validity
//! in archetype validation; the data-side consequence, that an instance code
//! must be in the bound value set, is what this module enforces at ingestion.
//!
//! `openehr_sdt::flat::validation::collect_constraint_binding_checks` walks the
//! COMPOSITION against its `WebTemplate` and returns one
//! [`ConstraintBindingCheck`](openehr_sdt::flat::validation::ConstraintBindingCheck) per bound coded value present in the instance.
//! Each check is resolved against the one terminology server with the
//! `value_set_validate` call, i.e. FHIR `ValueSet/$validate-code`.
//!
//! # Outcomes
//!
//! - No terminology server configured (the default): no check is collected
//!   and behaviour is byte-identical to a deployment without this module.
//! - Resolved and the code is a member: accepted.
//! - Resolved and the code is not a member, or its terminology does not know it: a [`ValidationKind::Terminology`]
//!   violation, `422`. It is a constraint violation rather than a service
//!   failure, so `on_error` does not apply.
//! - Unresolvable (server down, `5xx`, unknown value set or terminology): governed by
//!   `[terminology] on_error` — fail-closed rejects the composition, fail-open (the
//!   default) accepts it and logs a warning.
//!
//! NOTE: no openEHR spec maps `CODE_PHRASE.terminology_id` values to FHIR system
//! URIs, so the value is forwarded verbatim as the FHIR `system` parameter and a
//! deployment aligns the two in its terminology-server configuration — our own
//! design/extension.

use openehr_sdt::flat::webtemplate::model::WebTemplate;
use openehr_sdt::rm_instance::{ValidationKind, ValidationMessage};

use crate::service::FerroEhrService;
use crate::service::terminology::fhir::Membership;

impl FerroEhrService {
    /// Resolve every archetype constraint binding this COMPOSITION triggers
    /// against the terminology server, returning the violations found.
    ///
    /// Empty (and free of any remote call) when no terminology server is
    /// configured or the template carries no constraint binding.
    pub(in crate::service) async fn constraint_binding_violations(
        &self,
        composition: crate::service::ehr::validation::Submitted<'_>,
        wt: &WebTemplate,
    ) -> Vec<ValidationMessage> {
        use crate::service::ehr::validation::Submitted;
        use openehr_sdt::flat::validation::{
            collect_constraint_binding_checks, collect_constraint_binding_checks_typed,
        };
        let Some(server) = self.terminology_server() else {
            return Vec::new();
        };
        let checks = match composition {
            Submitted::Typed(typed) => collect_constraint_binding_checks_typed(typed, wt),
            Submitted::Canonical(value) => collect_constraint_binding_checks(value, wt),
        };
        if checks.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for check in checks {
            let asked = server.membership(
                &check.instance_terminology,
                &check.query_uri,
                &check.instance_code,
            );
            match asked.await {
                Membership::Member => {}
                Membership::NotMember => out.push(ValidationMessage {
                    path: check.path.clone(),
                    message: format!(
                        "code '{}' (terminology '{}') is not in the value set bound to \
                         constraint code '{}' ({}) — BASE master12 §Binding Terminology \
                         Value-sets to Archetypes",
                        check.instance_code,
                        check.instance_terminology,
                        check.ac_code,
                        check.query_uri,
                    ),
                    kind: ValidationKind::Terminology,
                }),
                Membership::Unchecked(reason) => {
                    if server.fail_on_error() {
                        out.push(ValidationMessage {
                            path: check.path.clone(),
                            message: format!(
                                "the value set bound to constraint code '{}' ({}) could not be \
                                 resolved and terminology.on_error is `refuse`: {}",
                                check.ac_code,
                                check.query_uri,
                                reason.as_str(),
                            ),
                            kind: ValidationKind::Terminology,
                        });
                    } else {
                        tracing::warn!(
                            ac_code = %check.ac_code,
                            query_uri = %check.query_uri,
                            terminology = %check.binding_terminology,
                            reason = reason.as_str(),
                            "constraint-binding value set unresolved; accepting the composition \
                             (terminology.on_error is `accept`)"
                        );
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "the tests state the bindings over canonical COMPOSITION fragments"
)]
mod tests {
    use std::sync::Arc;

    use openehr_sdt::flat::webtemplate::constraint::WebTemplateConstraintBinding;
    use openehr_sdt::flat::webtemplate::model::{WebTemplate, WebTemplateNode};
    use serde_json::{Value, json};

    use crate::service::ehr::validation::Submitted;
    use wiremock::matchers::{body_string_contains, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::service::terminology::config::TerminologyServerConfig;
    use crate::service::terminology::fhir::FhirTerminologyProvider;

    const BOUND_VS: &str = "http://vs.example/blood-group";
    const SNOMED: &str = "http://snomed.info/sct";

    /// A one-node template whose `DV_CODED_TEXT` leaf carries the ac-code
    /// constraint binding, and the matching instance value. The walk-matching
    /// machinery itself is covered in `openehr-its`; here the node IS the root
    /// so the test isolates the resolution semantics.
    fn bound_template() -> WebTemplate {
        let mut node = WebTemplateNode::new(
            "DV_CODED_TEXT".to_owned(),
            "/content[at0001]/value".to_owned(),
        );
        node.id = "blood_group".to_owned();
        node.constraint_bindings = vec![WebTemplateConstraintBinding {
            attr: "defining_code".to_owned(),
            ac_code: "ac0001".to_owned(),
            terminology: "SNOMED-CT".to_owned(),
            query_uri: BOUND_VS.to_owned(),
        }];
        WebTemplate {
            template_id: "binding.test.v1".to_owned(),
            sem_ver: None,
            version: "2.3".to_owned(),
            default_language: "en".to_owned(),
            languages: vec!["en".to_owned()],
            tree: node,
            other_details: indexmap::IndexMap::new(),
            archetype_refs: None,
        }
    }

    fn coded_instance(code: &str) -> Value {
        json!({
            "_type": "DV_CODED_TEXT",
            "value": "A positive",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": SNOMED },
                "code_string": code
            }
        })
    }

    /// A `$validate-code` server answering `result` for `member_code` and
    /// `false` for anything else.
    async fn validate_code_server(member_code: &str) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/ValueSet/$validate-code"))
            .and(body_string_contains(format!(
                r#""name":"url","valueUri":"{BOUND_VS}""#
            )))
            .and(body_string_contains(format!(
                r#""name":"code","valueCode":"{member_code}""#
            )))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "resourceType": "Parameters",
                "parameter": [{"name": "result", "valueBoolean": true}]
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/ValueSet/$validate-code"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "resourceType": "Parameters",
                "parameter": [{"name": "result", "valueBoolean": false}]
            })))
            .mount(&server)
            .await;
        server
    }

    /// A service whose terminology server is `base`, with the given fail-open /
    /// fail-closed posture.
    async fn service(base: &str, fail_on_error: bool) -> FerroEhrService {
        let db = testkit::db().await.expect("testkit database");
        service_on(base, fail_on_error, &db.pool())
    }

    /// [`service`] over the database `pool` reaches, which the caller keeps.
    fn service_on(base: &str, fail_on_error: bool, pool: &sqlx::PgPool) -> FerroEhrService {
        let cfg = TerminologyServerConfig {
            endpoint: ferrohealth_smart::config::endpoint::EndpointSection {
                url: ferrohealth_secret::secret_url::SecretUrl::new(base),
                timeout: ferrohealth_config::units::Duration::from_millis(800),
                ..ferrohealth_smart::config::endpoint::EndpointSection::default()
            },
            on_error: if fail_on_error {
                crate::service::terminology::config::OnError::Refuse
            } else {
                crate::service::terminology::config::OnError::Accept
            },
        };
        let server = FhirTerminologyProvider::new(&cfg).expect("build the terminology client");
        FerroEhrService::new(&crate::db::domain::DomainPools::from_shared(pool))
            .with_terminology_server(Arc::new(server))
    }

    /// A code the bound value set contains is accepted (BASE master12
    /// §"Binding Terminology Value-sets to Archetypes").
    #[tokio::test]
    async fn a_member_code_is_accepted() {
        let ts = validate_code_server("278149003").await;
        let service = service(&ts.uri(), false).await;
        let violations = service
            .constraint_binding_violations(
                Submitted::Canonical(&coded_instance("278149003")),
                &bound_template(),
            )
            .await;
        assert!(
            violations.is_empty(),
            "unexpected violations: {violations:?}"
        );
        assert_eq!(
            ts.received_requests().await.unwrap().len(),
            1,
            "the binding was resolved against the terminology server"
        );
    }

    /// A code the bound value set does NOT contain is a violation → 422. This
    /// is a resolved constraint violation, not a service failure, so
    /// `fail_on_error` must not change it.
    #[tokio::test]
    async fn a_non_member_code_is_refused_under_either_posture() {
        for fail_on_error in [false, true] {
            let ts = validate_code_server("278149003").await;
            let service = service(&ts.uri(), fail_on_error).await;
            let violations = service
                .constraint_binding_violations(
                    Submitted::Canonical(&coded_instance("999999")),
                    &bound_template(),
                )
                .await;
            assert_eq!(
                violations.len(),
                1,
                "a non-member code must be refused (fail_on_error = {fail_on_error})"
            );
            let v = &violations[0];
            assert_eq!(v.kind, ValidationKind::Terminology);
            assert_eq!(v.path, "/content[at0001]/value");
            assert!(v.message.contains("999999"), "got {}", v.message);
            assert!(v.message.contains("ac0001"), "got {}", v.message);
        }
    }

    /// Terminology server unreachable: fail-open (the default) accepts the
    /// composition, fail-closed rejects it. The observable difference is the
    /// whole point of `[terminology] on_error`.
    #[tokio::test]
    async fn an_unresolvable_binding_follows_fail_on_error() {
        // TEST-NET-1 (RFC 5737 §3: 192.0.2.0/24 "for use in documentation",
        // never routed on the public internet), so the provider's connect fails
        // the way a TS outage does, within the 800 ms request timeout. A
        // started-then-dropped mock server would leave a port the operating
        // system may hand to the next listener, which is not an unreachable
        // endpoint.
        let dead_uri = "http://192.0.2.1:1".to_owned();

        let open = service(&dead_uri, false).await;
        let violations = open
            .constraint_binding_violations(
                Submitted::Canonical(&coded_instance("278149003")),
                &bound_template(),
            )
            .await;
        assert!(
            violations.is_empty(),
            "fail-open must accept an unresolvable binding, got {violations:?}"
        );

        let closed = service(&dead_uri, true).await;
        let violations = closed
            .constraint_binding_violations(
                Submitted::Canonical(&coded_instance("278149003")),
                &bound_template(),
            )
            .await;
        assert_eq!(
            violations.len(),
            1,
            "fail-closed must reject an unresolvable binding"
        );
        assert!(
            violations[0].message.contains("on_error"),
            "the refusal names the posture that caused it, got {}",
            violations[0].message
        );
    }

    /// A `$validate-code` server that gives `status` and `body` to every question.
    async fn answering(status: u16, body: Value) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/ValueSet/$validate-code"))
            .respond_with(ResponseTemplate::new(status).set_body_json(body))
            .mount(&server)
            .await;
        server
    }

    /// An `OperationOutcome` with one issue of the `tx-issue-type` `code`.
    fn tx_issue(code: &str) -> Value {
        json!({
            "resourceType": "OperationOutcome",
            "issue": [{"severity": "error", "code": "code-invalid", "details": {"coding": [{
                "system": "http://hl7.org/fhir/tools/CodeSystem/tx-issue-type",
                "code": code
            }]}}]
        })
    }

    /// A code the server says does not exist is wrong, however it says so: it is
    /// refused under either setting, and never stored as "not checked".
    #[tokio::test]
    async fn a_code_its_terminology_does_not_know_is_refused_under_either_setting() {
        let ts = answering(422, tx_issue("invalid-code")).await;
        for fail_on_error in [false, true] {
            let violations = service(&ts.uri(), fail_on_error)
                .await
                .constraint_binding_violations(
                    Submitted::Canonical(&coded_instance("nonsense")),
                    &bound_template(),
                )
                .await;
            assert_eq!(violations.len(), 1, "fail_on_error = {fail_on_error}");
            assert!(
                violations[0].message.contains("is not in the value set"),
                "{}",
                violations[0].message
            );
        }
    }

    /// A `false` the server gives because it does not know the code system or the
    /// value set is no verdict on the code, so the setting decides.
    #[tokio::test]
    async fn a_question_the_server_cannot_judge_is_no_refusal_of_the_code() {
        let ts = answering(
            200,
            json!({
                "resourceType": "Parameters",
                "parameter": [
                    {"name": "result", "valueBoolean": false},
                    {"name": "message", "valueString": "the code system could not be found"},
                    {"name": "issues", "resource": tx_issue("not-found")}
                ]
            }),
        )
        .await;
        let composition = coded_instance("278149003");
        let kept = service(&ts.uri(), false)
            .await
            .constraint_binding_violations(Submitted::Canonical(&composition), &bound_template())
            .await;
        assert_eq!(kept, Vec::<ValidationMessage>::new());
        let refused = service(&ts.uri(), true)
            .await
            .constraint_binding_violations(Submitted::Canonical(&composition), &bound_template())
            .await;
        assert_eq!(refused.len(), 1);
        assert!(
            refused[0].message.contains("unknown-to-server"),
            "the refusal says nobody judged the code: {}",
            refused[0].message
        );
    }

    /// With no terminology server configured — the shipped default — the
    /// binding pass does nothing at all: no check is collected, no request is
    /// made, and commit behaviour is byte-identical to a deployment without
    /// this module.
    #[tokio::test]
    async fn the_disabled_default_resolves_nothing() {
        let ts = validate_code_server("278149003").await;
        let db = testkit::db().await.expect("testkit database");
        let service =
            FerroEhrService::new(&crate::db::domain::DomainPools::from_shared(&db.pool()));
        let violations = service
            // A code that WOULD be refused if the binding were resolved.
            .constraint_binding_violations(
                Submitted::Canonical(&coded_instance("999999")),
                &bound_template(),
            )
            .await;
        assert!(
            violations.is_empty(),
            "no binding is resolved without [terminology]"
        );
        assert_eq!(
            ts.received_requests().await.unwrap().len(),
            0,
            "no terminology request is made"
        );
    }

    /// A template with no constraint binding raises no question even with
    /// terminology configured — the pass is free for the overwhelmingly common
    /// unbound template.
    #[tokio::test]
    async fn an_unbound_template_makes_no_request() {
        let ts = validate_code_server("278149003").await;
        let service = service(&ts.uri(), true).await;
        let mut wt = bound_template();
        wt.tree.constraint_bindings.clear();
        let violations = service
            .constraint_binding_violations(Submitted::Canonical(&coded_instance("999999")), &wt)
            .await;
        assert_eq!(violations, Vec::<ValidationMessage>::new());
        assert_eq!(ts.received_requests().await.unwrap().len(), 0);
    }

    /// A request waiting on the terminology server keeps no connection: the
    /// one its earlier statements left kept is back in the pool while the
    /// server answers (#5774).
    #[tokio::test]
    async fn a_request_keeps_no_connection_while_the_terminology_server_answers() {
        let ts = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/ValueSet/$validate-code"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_delay(std::time::Duration::from_millis(400))
                    .set_body_json(json!({
                        "resourceType": "Parameters",
                        "parameter": [{"name": "result", "valueBoolean": true}]
                    })),
            )
            .mount(&ts)
            .await;
        let db = testkit::db().await.expect("testkit database");
        let service = service_on(&ts.uri(), false, &db.pool());
        let clinical = service.pool.clone();
        let in_use = || {
            clinical
                .size()
                .saturating_sub(u32::try_from(clinical.num_idle()).expect("an idle count fits u32"))
        };
        crate::db::acquire::request_scope(Box::pin(async {
            sqlx::query("SELECT 1")
                .execute(
                    &mut *crate::db::acquire::acquire(&clinical)
                        .await
                        .expect("a connection"),
                )
                .await
                .expect("an earlier statement");
            assert_eq!(in_use(), 1, "the scope keeps the connection");
            let instance = coded_instance("278149003");
            let template = bound_template();
            let (violations, during) = tokio::join!(
                service.constraint_binding_violations(Submitted::Canonical(&instance), &template),
                async {
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    in_use()
                }
            );
            assert!(
                violations.is_empty(),
                "unexpected violations: {violations:?}"
            );
            assert_eq!(during, 0, "no connection is kept while the server answers");
        }))
        .await;
    }
}
