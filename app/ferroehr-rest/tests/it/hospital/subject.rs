// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whom a record is about, to the staff of the hospital (#8277): the caller
//! who may read Eva's record reads her name beside it, without the ADMIN role,
//! and nobody else does. A restriction
//! answers as an EHR that is not there (EHDS Art. 8). The route is our own
//! design; which caller gets which answer is the matrix's table.

use std::time::{Duration, Instant};

use ferroehr::ids::EhrId;
use http::StatusCode;
use serde_json::{Value, json};

use crate::common::{BASE, EXT};
use crate::hospital::build::world;
use crate::hospital::world::{Answer, World, call};

/// The subject of Eva's record, or its `EHR_STATUS`, as `caller` reads it.
async fn read(world: &World, caller: &str, route: &str) -> Answer {
    let purpose = Some("TREAT");
    call(&world.app, caller, "GET", route, purpose, None).await
}

/// The parties the request `request_id` recorded as disclosed, once one has
/// landed or ten seconds have passed.
async fn disclosed(world: &World, request_id: &str) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let parties: Vec<String> = sqlx::query_scalar(
            "SELECT resource_id FROM audit.audit_event \
             WHERE request_id = $1 AND resource_class = 'demographic' \
               AND resource_id IS NOT NULL",
        )
        .bind(request_id)
        .fetch_all(&world.pool)
        .await
        .expect("read the audit store");
        if !parties.is_empty() || Instant::now() >= deadline {
            return parties;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Dr. Jansen holds the role of a clinician alone: she reads Eva's name with
/// the flags of her record, the id masked, and the log names Eva's `PERSON`.
/// The patient list stays closed to her.
#[tokio::test]
async fn a_clinician_reads_whose_record_she_opens() {
    let world = Box::pin(world()).await;
    let about = read(
        &world,
        "jansen",
        &format!("{EXT}/ehr/{}/subject", world.ehr),
    )
    .await;
    assert_eq!(about.status, StatusCode::OK, "{}", about.body);
    let shown = about.json();
    assert_eq!(shown["ehr_id"], json!(world.ehr), "{shown}");
    assert_eq!(shown["name"], "Eva Visser", "{shown}");
    assert_eq!(shown["is_queryable"], true, "{shown}");
    assert_eq!(shown["is_modifiable"], true, "{shown}");
    assert_eq!(shown["subject_namespace"], "demographic", "{shown}");
    assert!(
        !about.body.contains(&world.eva),
        "the subject id is masked: {shown}"
    );
    assert_eq!(
        disclosed(&world, &about.request_id()).await,
        vec![world.eva.clone()],
        "the read names the PERSON it disclosed"
    );
    let list = format!("{EXT}/admin/patient-list");
    let listed = call(&world.app, "jansen", "POST", &list, None, Some(&json!({}))).await;
    assert_eq!(listed.status, StatusCode::FORBIDDEN, "{}", listed.body);
}

/// The records of the newest page an application asks for in AQL, each with the
/// subject it names.
const PAGE: &str = "SELECT e/ehr_id/value, e/ehr_status/subject/external_ref/id/value \
     FROM EHR e ORDER BY e/time_created/value DESC LIMIT 50";

/// AQL lists each record of the hospital, Eva's and the one Gina has as a patient,
/// to the callers who may read its `EHR_STATUS` and to nobody else (#8418). A caller
/// who may not is told of a record by neither its row nor its subject.
#[tokio::test]
async fn a_page_of_records_in_aql_holds_those_the_caller_reads() {
    let world = Box::pin(world()).await;
    let body = json!({ "q": PAGE });
    let records = [&world.other_ehr, &world.ehr];
    for (caller, purpose, readable) in [
        ("jansen", "TREAT", vec![&world.ehr]),
        ("devries", "TREAT", vec![&world.ehr]),
        ("smit", "TREAT", vec![&world.ehr]),
        ("bakker", "TREAT", vec![]),
        ("gina", "TREAT", vec![]),
        ("hans", "HOPERAT", records.to_vec()),
        ("root", "HOPERAT", records.to_vec()),
    ] {
        let mut read = Vec::new();
        for ehr in records {
            let status = format!("{BASE}/ehr/{ehr}/ehr_status");
            let single = call(&world.app, caller, "GET", &status, Some(purpose), None).await;
            if single.status == StatusCode::OK {
                read.push(ehr);
            }
        }
        assert_eq!(read, readable, "{caller} reads these one by one");
        let query = format!("{BASE}/query/aql");
        let page = call(
            &world.app,
            caller,
            "POST",
            &query,
            Some(purpose),
            Some(&body),
        )
        .await;
        assert_eq!(page.status, StatusCode::OK, "{caller}: {}", page.body);
        let expected: Vec<Value> = readable
            .into_iter()
            .map(|ehr| {
                let subject = if *ehr == world.ehr {
                    &world.eva
                } else {
                    &world.people["gina"].person
                };
                json!([ehr, subject])
            })
            .collect();
        assert_eq!(
            page.json()["rows"],
            json!(expected),
            "{caller}: {}",
            page.body
        );
    }
}

/// Dr. Bakker has no care relationship with Eva and Gina is kept out by Eva's
/// restriction: each gets the answer of the record's `EHR_STATUS`, which
/// names nobody.
#[tokio::test]
async fn who_may_not_read_the_record_learns_no_name() {
    let world = Box::pin(world()).await;
    for caller in ["bakker", "gina"] {
        let about = read(&world, caller, &format!("{EXT}/ehr/{}/subject", world.ehr)).await;
        let status = read(
            &world,
            caller,
            &format!("{BASE}/ehr/{}/ehr_status", world.ehr),
        )
        .await;
        assert_eq!(about.status, status.status, "{caller}: {}", about.body);
        assert_ne!(about.status, StatusCode::OK, "{caller}: {}", about.body);
        assert_eq!(about.refusal(), status.refusal(), "{caller}");
        assert!(!about.body.contains("Visser"), "{caller}: {}", about.body);
        assert_eq!(about.json().get("name"), None::<&Value>, "{caller}");
    }
}

/// Since when Eva's record is archived reads the same for each caller who may
/// read it, and a refused one does not learn that it is (#8224).
#[tokio::test]
async fn who_may_read_the_record_learns_that_it_is_archived() {
    let world = Box::pin(world()).await;
    let ehr = [world.ehr.parse::<EhrId>().expect("the EHR's id")];
    world.svc.archive_ehrs(&ehr).await.expect("archived");

    let route = format!("{EXT}/ehr/{}/subject", world.ehr);
    let clinician = read(&world, "jansen", &route).await;
    assert_eq!(clinician.status, StatusCode::OK, "{}", clinician.body);
    let since = clinician.json()["archived_at"].clone();
    assert!(since.is_string(), "{}", clinician.body);
    let patient = format!("eva:{}", world.ehr);
    let own = call(&world.app, &patient, "GET", &route, None, None).await;
    assert_eq!(own.status, StatusCode::OK, "{}", own.body);
    assert_eq!(own.json()["archived_at"], since, "{}", own.body);
    for caller in ["bakker", "gina"] {
        let refused = read(&world, caller, &route).await;
        assert_ne!(refused.status, StatusCode::OK, "{caller}: {}", refused.body);
        assert!(
            !refused.body.contains("archived"),
            "{caller}: {}",
            refused.body
        );
    }

    world
        .svc
        .restore_archived_ehrs(&ehr)
        .await
        .expect("restored");
    let back = read(&world, "jansen", &route).await;
    assert!(back.json()["archived_at"].is_null(), "{}", back.body);
}
