// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The issuer the SMART discovery document describes, chosen by
//! `ferrohealth-smart`'s `describe`: `[auth] described_issuer`, else the one
//! SMART issuer whose metadata FerroEHR has; never by the names of the
//! `[auth.issuer.<name>]` tables. SMART
//! App Launch 2.2.0, Conformance, §Metadata requires the
//! `authorization_endpoint` a user launch starts at, and Backend Services,
//! §Retrieve `.well-known/smart-configuration`, the `token_endpoint` a backend
//! client reads; which of several issuers is described is our own design.

use ferrohealth_smart::config::{AuthSection, IssuerEntry};
use stub_server::MockServer;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use super::*;

/// An authorization server publishing its RFC 8414 metadata and the committed
/// key set.
async fn issuer_server() -> MockServer {
    let server = MockServer::start().await;
    let issuer = server.uri();
    Mock::given(method("GET"))
        .and(path("/.well-known/oauth-authorization-server"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "issuer": issuer,
            "authorization_endpoint": format!("{issuer}/authorize"),
            "token_endpoint": format!("{issuer}/token"),
            "jwks_uri": format!("{issuer}/jwks"),
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/jwks"))
        .respond_with(ResponseTemplate::new(200).set_body_string(include_str!(
            "../../../../../../../docs/conformance/party/smart/jwks.json"
        )))
        .mount(&server)
        .await;
    server
}

/// The `[auth.issuer.<name>]` table of an issuer at `issuer`, its metadata
/// read from it.
fn read(issuer: &str) -> IssuerEntry {
    test_support::entry(issuer)
}

/// The `[auth.issuer.<name>]` table of an issuer whose key set is a file,
/// so FerroEHR has none of its metadata.
fn file_only(issuer: &str) -> IssuerEntry {
    IssuerEntry {
        jwks_file: test_support::jwks_file().display().to_string(),
        ..test_support::entry(issuer)
    }
}

/// The authenticator trusting `entries`, the n-th as `[auth.issuer.i<n>]`,
/// the document served when `served`, describing the issuer `described`
/// names by its identifier, or by that name when no entry is at it; every
/// issuer read before it is handed back.
async fn authenticator(
    entries: Vec<IssuerEntry>,
    served: bool,
    described: Option<&str>,
) -> Result<Arc<Authenticator>, String> {
    let described = described.map(|named| {
        entries
            .iter()
            .position(|entry| entry.issuer.expose() == named)
            .map_or_else(|| named.to_owned(), |at| format!("i{at}"))
    });
    let mut config = AppConfig {
        auth: ferroehr::config::auth_section::AuthConfig {
            shared: Box::new(AuthSection {
                issuer: entries
                    .into_iter()
                    .enumerate()
                    .map(|(at, entry)| (format!("i{at}"), entry))
                    .collect(),
                described_issuer: described,
                ..AuthSection::default()
            }),
            ..ferroehr::config::auth_section::AuthConfig::default()
        },
        ..AppConfig::default()
    };
    config.auth.smart.discovery = served;
    let authenticator = Authenticator::new(&config, None, memory()).await?;
    read_issuers(&authenticator).await;
    Ok(authenticator)
}

/// Waits until every issuer `authenticator` reads in the background is read.
pub(crate) async fn read_issuers(authenticator: &Authenticator) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !authenticator.issuers_ready() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("every issuer is read");
}

/// The document `authenticator` describes under the default options.
fn document(authenticator: &Authenticator) -> Value {
    let Described::Document(document) = authenticator.smart_configuration(&SmartOptions::default())
    else {
        panic!("a document");
    };
    document
}

/// The `token_endpoint` and `authorization_endpoint` of the document.
fn endpoints(authenticator: &Authenticator) -> (Value, Value) {
    let document = document(authenticator);
    (
        document["authorization_endpoint"].clone(),
        document["token_endpoint"].clone(),
    )
}

/// One eligible issuer is described whichever table comes first.
#[tokio::test]
async fn the_one_eligible_issuer_is_described_in_any_table_order() {
    let persons = issuer_server().await;
    let expected = (
        json!(format!("{}/authorize", persons.uri())),
        json!(format!("{}/token", persons.uri())),
    );
    let tables = [
        read(&persons.uri()),
        file_only("https://basic-users.ferroehr.invalid"),
    ];
    let mut reversed = tables.to_vec();
    reversed.reverse();
    for entries in [tables.to_vec(), reversed] {
        let authenticator = authenticator(entries, true, None)
            .await
            .expect("one eligible issuer boots");
        assert_eq!(endpoints(&authenticator), expected);
    }
}

/// Several eligible issuers and no `described_issuer` refuse the start,
/// naming each issuer and the key.
#[tokio::test]
async fn several_eligible_issuers_without_the_key_are_refused() {
    let persons = issuer_server().await;
    let patients = issuer_server().await;
    let Err(message) = authenticator(
        vec![read(&persons.uri()), read(&patients.uri())],
        true,
        None,
    )
    .await
    else {
        panic!("several eligible issuers without described_issuer are refused");
    };
    assert!(message.contains("auth.described_issuer"), "{message}");
    assert!(message.contains(&persons.uri()), "{message}");
    assert!(message.contains(&patients.uri()), "{message}");
}

/// `described_issuer` picks one of several eligible issuers.
#[tokio::test]
async fn the_named_issuer_is_described() {
    let persons = issuer_server().await;
    let patients = issuer_server().await;
    let entries = vec![read(&persons.uri()), read(&patients.uri())];
    for named in [persons.uri(), patients.uri()] {
        let authenticator = authenticator(entries.clone(), true, Some(&named))
            .await
            .expect("the named issuer boots");
        assert_eq!(
            endpoints(&authenticator),
            (
                json!(format!("{named}/authorize")),
                json!(format!("{named}/token"))
            )
        );
    }
}

/// `described_issuer` naming no `[auth]` issuer is refused.
#[tokio::test]
async fn a_named_unknown_issuer_is_refused() {
    let persons = issuer_server().await;
    let Err(message) = authenticator(vec![read(&persons.uri())], true, Some("elsewhere")).await
    else {
        panic!("a named unknown issuer is refused");
    };
    assert!(
        message.contains("auth.described_issuer names the issuer \"elsewhere\""),
        "{message}"
    );
}

/// `described_issuer` naming an issuer whose metadata FerroEHR does not have
/// is refused.
#[tokio::test]
async fn a_named_issuer_without_metadata_is_refused() {
    let persons = issuer_server().await;
    let Err(message) = authenticator(
        vec![
            read(&persons.uri()),
            file_only("https://basic-users.ferroehr.invalid"),
        ],
        true,
        Some("https://basic-users.ferroehr.invalid"),
    )
    .await
    else {
        panic!("a named issuer without metadata is refused");
    };
    assert!(message.contains("auth.described_issuer"), "{message}");
    assert!(message.contains("issuer_metadata_file"), "{message}");
}

/// With the document not served, several eligible issuers refuse nothing and
/// no document is built.
#[tokio::test]
async fn an_unserved_document_refuses_nothing() {
    let persons = issuer_server().await;
    let patients = issuer_server().await;
    let authenticator = authenticator(
        vec![read(&persons.uri()), read(&patients.uri())],
        false,
        None,
    )
    .await
    .expect("discovery off boots");
    assert!(matches!(
        authenticator.smart_configuration(&SmartOptions::default()),
        Described::None
    ));
}
