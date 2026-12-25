// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The example `RESULT_SET`s of the stored queries. No specification governs
//! an example: our own design.

use serde_json::{Value, json};

/// Returns the `RESULT_SET` of the stored query for `COMPOSITION`s.
pub(super) fn compositions() -> Value {
    json!({
        "id": "0826851c-c4c2-4d61-92b9-410fb8275ff0",
        "meta": {
            "_type": "RESULTSET",
            "_schema_version": "1.1.0",
            "_created": "2026-07-26T09:12:44.512331Z",
            "_executed_aql": "SELECT e/ehr_id/value, c/context/start_time/value AS startTime, c/uid/value FROM EHR e CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.encounter.v1] WHERE c/context/start_time/value >= '2026-01-01'"
        },
        "name": "org.openehr::compositions",
        "q": "SELECT e/ehr_id/value, c/context/start_time/value AS startTime, c/uid/value FROM EHR e CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.encounter.v1] WHERE c/context/start_time/value >= $from",
        "columns": [
            { "name": "#0", "path": "/ehr_id/value" },
            { "name": "startTime", "path": "/context/start_time/value" },
            { "name": "#2", "path": "/uid/value" }
        ],
        "rows": [
            [ "7d44b88c-4199-4bad-97dc-d78268e01398",
              "2026-02-16T13:50:11.308+01:00",
              "8849182c-82ad-4088-a07f-48ead4180515::openEHRSys.example.com::1" ]
        ]
    })
}

/// Returns the `RESULT_SET` of the stored query for blood pressures.
pub(super) fn blood_pressures() -> Value {
    json!({
        "id": "0826851c-c4c2-4d61-92b9-410fb8275ff0",
        "meta": {
            "_type": "RESULTSET",
            "_schema_version": "1.1.0",
            "_created": "2026-07-26T09:12:44.512331Z",
            "_executed_aql": "SELECT e/ehr_id/value, o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude AS systolic, o/name FROM EHR e CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v1] WHERE o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude >= 36 AND o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/units = 'Cel'"
        },
        "name": "com.vendor::compositions",
        "q": "SELECT e/ehr_id/value, o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude AS systolic, o/name FROM EHR e CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v1] WHERE o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude >= $temperature_from AND o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/units = $temperature_unit",
        "columns": [
            { "name": "#0", "path": "/ehr_id/value" },
            { "name": "systolic", "path": "/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude" },
            { "name": "#2", "path": "/name" }
        ],
        "rows": [
            [ "7d44b88c-4199-4bad-97dc-d78268e01398", 140,
              { "_type": "DV_TEXT", "value": "Blood pressure" } ]
        ]
    })
}
