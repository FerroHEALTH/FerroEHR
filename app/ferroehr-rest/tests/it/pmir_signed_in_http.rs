// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who reads which record once the Registry merges a patient with a sign-in or a
//! representative (#8867), asked of the assembled router: each sign-in reaches its own
//! record as before the message, and the other patient's stays closed. PMIR 1.6.0
//! §2:3.93.4.1.3 leaves the Consumer's handling to its capabilities: our own design.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use axum::Router;
use ferroehr::config::authz::AuthzConfig;
use ferroehr::ids::VoId;
use ferroehr::privacy::PrivacyPolicy;
use ferroehr::privacy::config::PrivacyConfig;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::FeedSender;
use ferroehr::service::demographic::identity_feed::apply::Applied;
use ferroehr::service::demographic::identity_feed::config::{IdentifierDomain, PixConfig};
use ferroehr::service::demographic::identity_feed::subscribe::Subscription;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::ehr_index::config::PixmConfig;
use ferroehr::service::ehr_index::ihe::IheIdentitySource;
use ferroehr::service::ehr_index::provider::EhrIndexProvider;
use ferroehr_rest::extensions::access::authz::AuthzHandle;
use ferroehr_rest::extensions::management::Observability;
use ferrohealth_secret::secret_url::SecretUrl;
use ferrohealth_smart::config::endpoint::EndpointSection;
use fhir_types::r4::identifier::Identifier;
use fhir_types::r4::patient::{Patient, PatientLink};
use fhir_types::r4::reference::Reference;
use http::StatusCode;
use ihe_iti::pmir::server::notification::{self, Addressing, Notice};
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, Request, ResponseTemplate};

use crate::access_log_reads_http::{get, token_with_role};
use crate::basic_binding_http::{capability, granted_over, named};
use crate::basic_person_scopes_http::{READ, RECORDS};
use crate::common::{self, BASE};
use crate::contact_point_http::ehr_naming;
use crate::policy_fixture::{as_admin, care_writer, create, grant, granting};
use crate::portal_representatives_http::{
    PORTAL, PROVIDER, config, interval, record, representation,
};

/// The pseudonyms' domain.
pub(crate) const CLINICAL: &str = "urn:oid:2.999.7.1";
/// The patient numbers' domain.
pub(crate) const NATIONAL: &str = "urn:oid:2.999.4.1";
/// The Registry's own domain, which it repeats in every `Patient` (PMIR 1.6.0 §2:3.93.4.1.3).
const MASTER: &str = "https://pix.example";
/// The issuer and the client the Registry sends as.
const MACHINES: &str = "https://as.example";
const REGISTRY_CLIENT: &str = "ferropix";
/// The feed route's URL under the public root.
const FEED: &str = "https://cdr.example.com/pmir/feed";
/// The shipped patient template, which the default mapping names.
const TEMPLATE: &str = "openEHR-DEMOGRAPHIC-PERSON.patient.v3.0.0";

/// How somebody signs in to read a patient's record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reader {
    /// Nobody does.
    Nobody,
    /// The patient themself.
    Themself,
    /// Their representative.
    Representative,
    /// Somebody who represents them from a later day.
    LaterRepresentative,
}

/// One patient of the Registry, with their record here. Whoever reads it signs in as `user`.
pub(crate) struct Somebody {
    pub(crate) pix: String,
    pub(crate) person: VoId,
    pub(crate) pseudonym: String,
    pub(crate) number: &'static str,
    pub(crate) user: &'static str,
    pub(crate) ehr: String,
    /// Whoever represents them from a later day, as a patient with a record of their own.
    later: Option<Box<Self>>,
}

/// The assembled server and the Registry, which merges Ben into Eva.
pub(crate) struct World {
    db: testkit::TestDb,
    pub(crate) svc: Arc<FerroEhrService>,
    pub(crate) app: Router,
    stated: Arc<Mutex<BTreeMap<String, Patient>>>,
    _registry: stub_server::MockServer,
    subscription: Subscription,
    pub(crate) eva: Somebody,
    pub(crate) ben: Somebody,
}

fn text(value: &str) -> Value {
    json!({ "_type": "DV_TEXT", "value": value })
}

/// A `PERSON` of the shipped patient template with `identifiers` as `(issuer, id, type)`,
/// which declares the pseudonym `subject`.
fn person(identifiers: &[(&str, &str, &str)], subject: Option<&str>) -> Value {
    let archetype = "openEHR-DEMOGRAPHIC-PERSON.patient.v3";
    let value = |(issuer, id, kind): (&str, &str, &str)| json!({ "_type": "DV_IDENTIFIER", "issuer": issuer, "id": id, "type": kind });
    let mut items: Vec<Value> = identifiers
        .iter()
        .map(|one| {
            json!({ "_type": "ELEMENT", "archetype_node_id": "id3",
                "name": text("Patient identifier"), "value": value(*one) })
        })
        .collect();
    items.extend(subject.map(|subject| {
        json!({ "_type": "ELEMENT", "archetype_node_id": "id36",
            "name": { "_type": "DV_CODED_TEXT", "value": "record_subject",
                "defining_code": { "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr_access" },
                    "code_string": "record_subject" } },
            "value": value((CLINICAL, subject, "PI")) })
    }));
    json!({
        "_type": "PERSON", "archetype_node_id": archetype, "name": text("Synthetic"),
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "template_id": { "_type": "TEMPLATE_ID", "value": TEMPLATE } },
        "details": { "_type": "ITEM_TREE", "archetype_node_id": "id2", "name": text("Details"),
            "items": items },
        "identities": [{ "_type": "PARTY_IDENTITY", "archetype_node_id": "id6",
            "name": text("Legal name"),
            "details": { "_type": "ITEM_TREE", "archetype_node_id": "id7", "name": text("Name"),
                "items": [{ "_type": "ELEMENT", "archetype_node_id": "id8",
                    "name": text("Full name"), "value": text("Synthetic Patient") }] } }]
    })
}

impl Somebody {
    /// The patient with `number`, whose record `reader` reads by signing in as `user`.
    async fn known(
        svc: &FerroEhrService,
        (user, number): (&'static str, &'static str),
        reader: Reader,
    ) -> Self {
        let pseudonym = Uuid::now_v7().to_string();
        let login = (PORTAL, user, "login");
        let mut identifiers = vec![(NATIONAL, number, "NI")];
        if reader == Reader::Themself {
            identifiers.push(login);
        }
        let body = person(&identifiers, Some(&pseudonym));
        let patient = Box::pin(create(svc, PartyKind::Person, &body)).await;
        let validity = match reader {
            Reader::Nobody | Reader::Themself | Reader::Representative => None,
            Reader::LaterRepresentative => Some(interval("2100-01-01", "2100-12-31")),
        };
        let mut later = None;
        let signs_in = match reader {
            Reader::Nobody => None,
            Reader::Themself => Some(patient),
            Reader::Representative | Reader::LaterRepresentative => {
                let own = Uuid::now_v7().to_string();
                let own = (reader == Reader::LaterRepresentative).then_some(own);
                let body = person(&[login], own.as_deref());
                let other = Box::pin(create(svc, PartyKind::Person, &body)).await;
                if let Some(pseudonym) = own {
                    let ehr = ehr_naming(svc, CLINICAL, &pseudonym).await;
                    let pix = Uuid::now_v7().to_string();
                    let own = Self {
                        pix,
                        person: other,
                        pseudonym,
                        number,
                        user,
                        ehr,
                        later: None,
                    };
                    later = Some(Box::new(own));
                }
                let relationship = representation(other, patient, "254", validity);
                as_admin(Box::pin(record(svc, &relationship))).await;
                Some(other)
            }
        };
        if let Some(who) = signs_in {
            reads(svc, who).await;
        }
        let ehr = ehr_naming(svc, CLINICAL, &pseudonym).await;
        Self {
            pix: Uuid::now_v7().to_string(),
            person: patient,
            pseudonym,
            number,
            user,
            ehr,
            later,
        }
    }
}

/// Grants the `PERSON` `who` the scopes of reading a record.
async fn reads(svc: &FerroEhrService, who: VoId) {
    let scopes = READ
        .split_whitespace()
        .map(|scope| named("scope", scope))
        .collect();
    let held = vec![capability("hold_scopes", scopes)];
    as_admin(Box::pin(granted_over(svc, &who.to_string(), held, None))).await;
}

/// The Registry's `Patient` `id` with `identifiers` as `(system, value)`.
fn patient(id: &str, identifiers: &[(&str, &str)]) -> Patient {
    Patient {
        id: Some(id.to_owned()),
        identifier: std::iter::once(&(MASTER, id))
            .chain(identifiers)
            .map(|(system, value)| Identifier {
                system: Some((*system).into()),
                value: Some((*value).into()),
                ..Identifier::default()
            })
            .collect(),
        active: Some(true.into()),
        ..Patient::default()
    }
}

/// The Registry, which answers with the patients of `stated` as they stand.
async fn registry(stated: &Arc<Mutex<BTreeMap<String, Patient>>>) -> stub_server::MockServer {
    let server = stub_server::MockServer::start().await;
    let one = Arc::clone(stated);
    Mock::given(method("GET"))
        .and(path_regex("^/fhir/Patient/[^/]+$"))
        .respond_with(move |request: &Request| {
            let id = request.url.path().rsplit('/').next().unwrap_or_default();
            let stated = one.lock().unwrap_or_else(PoisonError::into_inner);
            let answer = stated.get(id).map_or_else(
                || {
                    ResponseTemplate::new(404).set_body_json(json!({
                        "resourceType": "OperationOutcome",
                        "issue": [{ "severity": "error", "code": "not-found" }] }))
                },
                |patient| ResponseTemplate::new(200).set_body_json(patient),
            );
            answer.insert_header("content-type", "application/fhir+json")
        })
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/fhir/Patient/_search"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "resourceType": "Bundle", "type": "searchset", "total": 0 }))
                .insert_header("content-type", "application/fhir+json"),
        )
        .mount(&server)
        .await;
    server
}

/// A service over `pool` with the pseudonyms of the clinical domain.
pub(crate) fn indexed(pool: &sqlx::PgPool) -> FerroEhrService {
    let index = IheIdentitySource::new(&PixmConfig {
        endpoint: EndpointSection {
            url: SecretUrl::new("https://pix.example/fhir"),
            ..EndpointSection::default()
        },
        assigning_authority: CLINICAL.to_owned(),
        ..PixmConfig::default()
    })
    .expect("the identity source builds");
    let policy = PrivacyPolicy::from(&PrivacyConfig {
        subject_namespaces: vec![CLINICAL.to_owned()],
        ..PrivacyConfig::default()
    });
    FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(pool))
        .with_privacy(Arc::new(policy))
        .with_ehr_index(EhrIndexProvider::Ihe(Arc::new(index)))
}

/// [`indexed`] with the feed and the shipped mapping.
async fn service(pool: &sqlx::PgPool) -> FerroEhrService {
    granting(indexed(pool))
        .await
        .with_pmir_identifier_domains(&[IdentifierDomain {
            system: NATIONAL.to_owned(),
            identifier_type: "NI".to_owned(),
        }])
}

/// The router over `svc`, which binds a portal login, and a Basic user of the same name, to
/// the `PERSON` that carries it as its `login`.
async fn router(svc: &Arc<FerroEhrService>, pool: &sqlx::PgPool) -> Router {
    let mut config = config();
    for entry in config.auth.shared.issuer.values_mut() {
        if let Some(party) = entry.party.as_mut() {
            "login".clone_into(&mut party.identifier_type);
        }
    }
    config.rbac.role_issuers = vec![common::name_of(PORTAL)];
    common::with_basic_users(&mut config, svc, pool, &[("root", &["ADMIN"])]).await;
    for user in ["eva", "ben"] {
        common::portal_basic_user(&mut config, user, (PORTAL, user));
    }
    let mut authz = AuthzConfig::default();
    authz.rbac.enabled = true;
    let handle = AuthzHandle::build(&authz, &config.api.base_path).map(Arc::new);
    common::build_full(config, Arc::clone(svc), handle, Observability::default()).await
}

impl World {
    /// Eva and Ben, both known to the Registry, read by `eva` and `ben`.
    pub(crate) async fn known(eva: Reader, ben: Reader) -> Self {
        let (db, pool) = common::migrated_pool().await;
        let svc = Arc::new(Box::pin(service(&pool)).await);
        Box::pin(grant(
            &svc,
            MACHINES,
            REGISTRY_CLIENT,
            &[care_writer(PROVIDER)],
        ))
        .await;
        let eva = Box::pin(Somebody::known(&svc, ("eva", "NAT-EVA"), eva)).await;
        let ben = Box::pin(Somebody::known(&svc, ("ben", "NAT-BEN"), ben)).await;
        let app = Box::pin(router(&svc, &pool)).await;
        let stated = Arc::default();
        let registry = registry(&stated).await;
        let subscription = Subscription::new(
            &PixConfig {
                endpoint: EndpointSection {
                    url: SecretUrl::new(format!("{}/fhir", registry.uri())),
                    ..EndpointSection::default()
                },
                feed_issuer: MACHINES.to_owned(),
                feed_client_id: REGISTRY_CLIENT.to_owned(),
                ..PixConfig::default()
            },
            FEED,
        )
        .expect("the subscriber builds");
        let world = Self {
            db,
            svc,
            app,
            stated,
            _registry: registry,
            subscription,
            eva,
            ben,
        };
        world.states_apart("known").await;
        world
    }

    /// The Registry states the two as two patients, in the message `id`.
    pub(crate) async fn states_apart(&self, id: &str) {
        let notices = [&self.eva, &self.ben].map(|one| {
            let identifiers = [(NATIONAL, one.number), (CLINICAL, one.pseudonym.as_str())];
            Notice::Updated(Box::new(patient(&one.pix, &identifiers)))
        });
        let applied = self.sends(id, &notices).await;
        assert_eq!(applied, [Applied::Applied(id.to_owned())]);
    }

    /// The store.
    pub(crate) fn pool(&self) -> sqlx::PgPool {
        self.db.pool()
    }

    /// The Registry states Eva with her pseudonym and no number, in the message `id`.
    pub(crate) async fn states_eva_without_a_number(&self, id: &str) {
        let pseudonym = [(CLINICAL, self.eva.pseudonym.as_str())];
        let notice = Notice::Updated(Box::new(patient(&self.eva.pix, &pseudonym)));
        let applied = self.sends(id, &[notice]).await;
        assert_eq!(applied, [Applied::Applied(id.to_owned())]);
    }

    /// The Registry deletes Eva.
    pub(crate) async fn deletes_eva(&self) {
        let identifiers = [(NATIONAL, self.eva.number)];
        let gone = Notice::Deleted(Box::new(patient(&self.eva.pix, &identifiers)));
        self.stated
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.eva.pix);
        let applied = self.sends("deleted", &[gone]).await;
        assert_eq!(applied, [Applied::Applied("deleted".to_owned())]);
    }

    /// The Registry states Eva with the numbers and the pseudonyms of both, in the message `id`.
    pub(crate) async fn states_both(&self, id: &str) {
        let notice = Notice::Updated(Box::new(self.both()));
        let applied = self.sends(id, &[notice]).await;
        assert_eq!(applied, [Applied::Applied(id.to_owned())]);
    }

    /// Eva as the Registry states them after the merge.
    fn both(&self) -> Patient {
        let both = [
            (NATIONAL, self.eva.number),
            (NATIONAL, self.ben.number),
            (CLINICAL, self.eva.pseudonym.as_str()),
            (CLINICAL, self.ben.pseudonym.as_str()),
        ];
        patient(&self.eva.pix, &both)
    }

    /// The Registry merges Ben into Eva; what the applier made of the message.
    pub(crate) async fn merges(&self) -> Vec<Applied> {
        let gone = Patient {
            active: Some(false.into()),
            link: vec![PatientLink {
                other: Reference {
                    reference: Some(format!("Patient/{}", self.eva.pix).as_str().into()),
                    ..Reference::default()
                },
                r#type: "replaced-by".into(),
                ..PatientLink::default()
            }],
            ..patient(&self.ben.pix, &[])
        };
        let notices = [
            Notice::Merged(Box::new(gone)),
            Notice::Updated(Box::new(self.both())),
        ];
        self.sends("merge", &notices).await
    }

    /// The Registry sends `notices` as the message `id`; what the applier made of it.
    async fn sends(&self, id: &str, notices: &[Notice]) -> Vec<Applied> {
        for notice in notices {
            if let Notice::Updated(patient) | Notice::Merged(patient) = notice {
                let id = patient.id.clone().expect("a Patient.id");
                self.stated
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(id, Patient::clone(patient));
            }
        }
        let bundle = notification::message(
            notices,
            &Addressing {
                message_id: id,
                history_id: &Uuid::now_v7().to_string(),
                registry: &Url::parse("https://pix.example/fhir").expect("a URL"),
                destination: &Url::parse(FEED).expect("a URL"),
            },
        );
        let sender = FeedSender {
            issuer: MACHINES.to_owned(),
            client_id: REGISTRY_CLIENT.to_owned(),
        };
        let body = serde_json::to_vec(&bundle).expect("the message writes");
        self.svc
            .pmir_receive(&sender, Some("application/fhir+json"), &body, FEED)
            .await
            .expect("the message is stored");
        self.applies().await
    }

    /// What the applier makes of what is due.
    pub(crate) async fn applies(&self) -> Vec<Applied> {
        let mut applied = Vec::new();
        while let Some(one) = Box::pin(self.svc.pmir_apply_next(Uuid::now_v7(), &self.subscription))
            .await
            .expect("the apply runs")
        {
            applied.push(one);
        }
        applied
    }

    /// Asserts that whoever signs in as `user`, by a token and with a Basic sign-in, in a
    /// read and in a query, reaches the records of `open` and is refused those of `closed`.
    pub(crate) async fn assert_reaches(
        &self,
        user: &str,
        open: &[&Somebody],
        closed: &[&Somebody],
        when: &str,
    ) {
        self.svc.grants().refresh().await.expect("the copy reads");
        let aql = urlencoding::encode(RECORDS);
        for (records, reached) in [(open, true), (closed, false)] {
            for record in records {
                let ehr = &record.ehr;
                let token = token_with_role(Some(user), ehr);
                let basic = common::basic_credential(user);
                for (by, credential) in [("a token", token), ("Basic", basic)] {
                    let case = format!("{when}: {user} by {by}, the record of {}", record.user);
                    let uri = format!("{BASE}/ehr/{ehr}");
                    let (status, body) = get(&self.app, &uri, &credential).await;
                    assert_answer(status, &body, reached, &format!("{case}, a read"));
                    let uri = format!("{BASE}/query/aql?ehr_id={ehr}&q={aql}");
                    let (status, page) = get(&self.app, &uri, &credential).await;
                    assert_answer(status, &page, reached, &format!("{case}, a query"));
                    if reached {
                        assert_eq!(page["rows"], json!([[ehr]]), "{case}: {page}");
                    }
                }
            }
        }
    }
}

/// Asserts that an answer of `status` with `body` is the record, or the refusal of it.
fn assert_answer(status: StatusCode, body: &Value, reached: bool, case: &str) {
    if reached {
        assert_eq!(status, StatusCode::OK, "{case}: {body}");
    } else {
        assert_eq!(status, StatusCode::FORBIDDEN, "{case}: {body}");
        assert!(body.to_string().contains("refused-"), "{case}: {body}");
    }
}

#[tokio::test]
async fn a_patient_reaches_their_own_record_alone_after_a_merge_into_them() {
    let w = World::known(Reader::Themself, Reader::Nobody).await;
    w.assert_reaches("eva", &[&w.eva], &[&w.ben], "before")
        .await;

    w.merges().await;

    w.assert_reaches("eva", &[&w.eva], &[&w.ben], "after").await;
}

#[tokio::test]
async fn a_patient_reaches_their_own_record_alone_after_a_merge_of_them() {
    let w = World::known(Reader::Nobody, Reader::Themself).await;
    w.assert_reaches("ben", &[&w.ben], &[&w.eva], "before")
        .await;

    w.merges().await;

    w.assert_reaches("ben", &[&w.ben], &[&w.eva], "after").await;
}

#[tokio::test]
async fn a_representative_reaches_one_record_alone_after_a_merge_into_that_patient() {
    let w = World::known(Reader::Representative, Reader::Nobody).await;
    w.assert_reaches("eva", &[&w.eva], &[&w.ben], "before")
        .await;

    w.merges().await;

    w.assert_reaches("eva", &[&w.eva], &[&w.ben], "after").await;
}

#[tokio::test]
async fn a_representative_reaches_one_record_alone_after_a_merge_of_that_patient() {
    let w = World::known(Reader::Nobody, Reader::Representative).await;
    w.assert_reaches("ben", &[&w.ben], &[&w.eva], "before")
        .await;

    w.merges().await;

    w.assert_reaches("ben", &[&w.ben], &[&w.eva], "after").await;
}

/// A representation that begins later opens neither record, whichever way they merge, to
/// somebody who does reach their own.
#[tokio::test]
async fn a_representative_from_a_later_day_reaches_neither_after_a_merge() {
    let w = World::known(Reader::LaterRepresentative, Reader::LaterRepresentative).await;
    let both = [&w.eva, &w.ben];
    let reaches = async |when: &str| {
        for one in both {
            let own = one.later.as_deref().expect("a representative");
            w.assert_reaches(one.user, &[own], &both, when).await;
        }
    };
    reaches("before").await;

    w.merges().await;

    reaches("after").await;
}
