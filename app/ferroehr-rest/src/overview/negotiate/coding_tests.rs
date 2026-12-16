// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

use axum::body::to_bytes;
use axum::response::Response;
use bytes::Bytes;
use ferroehr::service::response::ReadBody;
use ferroehr::storage::gzip::deflate;
use ferroehr::storage::stored_text::StoredText;
use ferrohealth_server::section::ServerSection;
use http::{HeaderMap, HeaderValue, StatusCode, header};
use openehr_rm::prelude::DvText;

use super::{Precompressed, gzip_preferred};
use crate::overview::negotiate::body::respond_read;

/// A canonical `DV_TEXT` body long enough to reach the default threshold.
fn text() -> String {
    format!(
        "{{\"_type\":\"DV_TEXT\",\"value\":\"{}\"}}",
        "a".repeat(4096)
    )
}

fn accepting(value: &str) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(
        header::ACCEPT_ENCODING,
        HeaderValue::from_str(value).unwrap(),
    );
    h
}

fn on() -> Precompressed {
    Precompressed::of(&ServerSection::default())
}

fn off() -> Precompressed {
    Precompressed::of(&ServerSection {
        compression: false,
        ..ServerSection::default()
    })
}

/// The stored text of `text`, kept beside its gzip member.
fn stored(text: &str) -> StoredText {
    StoredText::of_gzip(Bytes::from(deflate(text.as_bytes()))).unwrap()
}

async fn bytes_of(resp: Response) -> Bytes {
    to_bytes(resp.into_body(), usize::MAX).await.unwrap()
}

#[test]
fn gzip_is_chosen_when_no_offered_coding_outweighs_it() {
    for admitting in [
        "gzip",
        "x-gzip",
        "GZIP",
        "gzip, deflate, br",
        "br, gzip",
        "br;q=0.5, gzip",
        "gzip;q=0.8, identity;q=0.5",
        "*",
        "*;q=0.5, identity;q=0.2",
        "identity;q=0, gzip",
        "deflate, gzip;q=0.001",
    ] {
        assert!(gzip_preferred(&accepting(admitting)), "{admitting}");
    }
}

#[test]
fn gzip_is_not_chosen_when_refused_absent_or_outweighed() {
    for refusing in [
        "",
        "identity",
        "deflate",
        "br",
        "gzip;q=0",
        "gzip;q=0.000",
        "*;q=0",
        "gzip;q=0.5, br",
        "gzip;q=0.5, identity",
        "gzip;q=0.5, *",
        "*, gzip;q=0",
        "gzip;q=1.5",
        "gzip;q=0.1234",
        "gzip;q=x",
    ] {
        assert!(!gzip_preferred(&accepting(refusing)), "{refusing}");
    }
    assert!(!gzip_preferred(&HeaderMap::new()), "no Accept-Encoding");
}

#[test]
fn the_policy_follows_the_servers_compression_and_its_threshold() {
    let gzip = accepting("gzip");
    let min = usize::try_from(ServerSection::default().compression_min_size.bytes()).unwrap();
    assert!(on().serves(&gzip, min));
    assert!(!on().serves(&gzip, min - 1), "below the threshold");
    assert!(!off().serves(&gzip, min), "compression is off");
    assert!(
        on().varies(),
        "a read varies by coding while compression is on"
    );
    assert!(!off().varies(), "and by nothing while it is off");
}

#[tokio::test]
async fn a_canonical_json_read_serves_the_stored_member_to_a_gzip_client() {
    let text = text();
    let read = stored(&text);
    let member = read.gzip().unwrap().clone();
    let resp = respond_read::<DvText>(
        &accepting("gzip, br"),
        StatusCode::OK,
        (ReadBody::RawJson(read), on()),
        "value",
    );
    assert_eq!(resp.status(), StatusCode::OK);
    let h = resp.headers();
    assert_eq!(h[header::CONTENT_TYPE], "application/json");
    assert_eq!(h[header::CONTENT_ENCODING], "gzip");
    assert_eq!(h[header::VARY], "accept-encoding");
    assert_eq!(bytes_of(resp).await, member, "the stored member, unchanged");
}

#[tokio::test]
async fn every_other_read_serves_the_text_as_before() {
    let text = text();
    for (headers, policy) in [
        (accepting("identity"), on()),
        (accepting("br"), on()),
        (HeaderMap::new(), on()),
        (accepting("gzip"), off()),
    ] {
        let resp = respond_read::<DvText>(
            &headers,
            StatusCode::OK,
            (ReadBody::RawJson(stored(&text)), policy),
            "value",
        );
        assert!(resp.headers().get(header::CONTENT_ENCODING).is_none());
        assert!(resp.headers().get(header::VARY).is_none());
        assert_eq!(bytes_of(resp).await, text.as_bytes());
    }
    // A body the store kept as text has no member to serve.
    let resp = respond_read::<DvText>(
        &accepting("gzip"),
        StatusCode::OK,
        (ReadBody::RawJson(StoredText::from(text.clone())), on()),
        "value",
    );
    assert!(resp.headers().get(header::CONTENT_ENCODING).is_none());
    assert_eq!(bytes_of(resp).await, text.as_bytes());
}

#[tokio::test]
async fn an_xml_read_is_rendered_from_the_text_whatever_the_coding() {
    let text = text();
    let mut headers = accepting("gzip");
    headers.insert(header::ACCEPT, HeaderValue::from_static("application/xml"));
    let resp = respond_read::<DvText>(
        &headers,
        StatusCode::OK,
        (ReadBody::RawJson(stored(&text)), on()),
        "value",
    );
    assert!(resp.headers().get(header::CONTENT_ENCODING).is_none());
    let xml = bytes_of(resp).await;
    assert!(
        xml.starts_with(b"<value "),
        "{}",
        String::from_utf8_lossy(&xml)
    );
}
