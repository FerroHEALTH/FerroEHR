// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Every identifier the server mints carries the licence stamp
//! (`ferroehr::licence::stamp`), through the real commit path against the
//! shared test database: the EHR id, the versioned-object id and the
//! contribution id of a committed composition, under the fail-safe key for a
//! build with no embedded token and under a licence's key once one is in
//! force.

use std::collections::BTreeMap;

use ferroehr::ids::EhrId;
use ferroehr::licence::document::{Licence, Use};
use ferroehr::licence::stamp::{StampKey, timestamp_ms};
use ferroehr::licence::state::{LicenceState, Source};
use ferroehr::licence::verify::Verified;
use ferroehr::service::FerroEhrService;
use jiff::civil::date;
use serde_json::json;
use uuid::Uuid;

use crate::fixtures::commit_audit;
use crate::fixtures::{change_type, composition, vo_of};

/// A licence in force for the service builder, bypassing the token chain the
/// unit tests already cover: the builder only needs the document to derive
/// the stamp key.
fn licensed(id: Uuid) -> LicenceState {
    LicenceState::Licensed {
        verified: Verified {
            licence: Licence {
                id,
                licensee: "Example Hospital NV".to_owned(),
                issued: date(2026, 9, 11),
                not_before: date(2026, 9, 11),
                not_after: date(2099, 12, 31),
                permitted_use: Use::Commercial,
            },
            signer: pgp::types::Fingerprint::V4([0; 20]),
            signed_at: jiff::Timestamp::UNIX_EPOCH,
            signer_expires_at: None,
        },
        source: Source::Configured,
        configured_failure: None,
    }
}

/// Commits one composition and returns `(versioned-object id, contribution id)`.
async fn commit_one(svc: &FerroEhrService, ehr_id: EhrId) -> (Uuid, Uuid) {
    let contribution = json!({
        "_type": "CONTRIBUTION",
        "versions": [{
            "_type": "ORIGINAL_VERSION",
            "commit_audit": commit_audit("249", "creation", "author"),
            "lifecycle_state": change_type("532", "complete"),
            "data": composition("stamped"),
        }],
        "audit": commit_audit("249", "creation", "author")
    });
    let created = svc
        .create_ehr_contribution(ehr_id, contribution)
        .await
        .expect("contribution commits");
    let contribution_id = created.body["uid"]["value"]
        .as_str()
        .expect("contribution uid")
        .parse::<Uuid>()
        .expect("contribution uid is a uuid");
    let version_uid = created.body["versions"][0]["id"]["value"]
        .as_str()
        .expect("version uid")
        .to_owned();
    let vo = vo_of(&version_uid)
        .parse::<Uuid>()
        .expect("object id is a uuid");
    (vo, contribution_id)
}

#[tokio::test]
async fn every_server_minted_identifier_carries_the_stamp_in_force() {
    let db = testkit::db().await.expect("testkit database");

    // A bare service: no licence in force, the fail-safe key.
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()));
    let fail_safe = StampKey::fail_safe();
    let ehr_id = crate::fixtures::create_ehr(&svc).await;
    assert!(fail_safe.carries(ehr_id.0), "EHR id {ehr_id:?}");
    let (vo, contribution) = commit_one(&svc, ehr_id).await;
    assert!(fail_safe.carries(vo), "versioned-object id {vo}");
    assert!(
        fail_safe.carries(contribution),
        "contribution id {contribution}"
    );

    // With a licence in force: its key, and the fail-safe key no longer matches.
    let licence_id = Uuid::now_v7();
    let key = StampKey::for_licence(licence_id);
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&db.pool()))
        .with_licence(licensed(licence_id));
    assert!(svc.licence().is_licensed());
    // One stamp of sixteen bits matches another key once in 65536, and the identifiers of one
    // millisecond have one stamp, so each kind is asked in four: once in 2^64.
    let mut minted: [BTreeMap<Option<u64>, Uuid>; 3] = Default::default();
    while minted.iter().any(|kind| kind.len() < 4) {
        let ehr_id = crate::fixtures::create_ehr(&svc).await;
        assert!(key.carries(ehr_id.0), "EHR id {ehr_id:?}");
        let (vo, contribution) = commit_one(&svc, ehr_id).await;
        assert!(key.carries(vo), "versioned-object id {vo}");
        assert!(key.carries(contribution), "contribution id {contribution}");
        for (kind, id) in minted.iter_mut().zip([ehr_id.0, vo, contribution]) {
            kind.insert(timestamp_ms(id), id);
        }
    }
    for (kind, name) in minted
        .iter()
        .zip(["EHR", "versioned-object", "contribution"])
    {
        assert!(
            !kind.values().all(|id| fail_safe.carries(*id)),
            "the fail-safe key takes the {name} ids for its own: {kind:?}"
        );
    }
}
