// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's status page props: the current `EHR_STATUS` and the facts of
//! its `EHR`.
//!
//! The subject id never reaches the page: the header draws its masked last
//! characters, and the status names only whether it has a subject and its
//! namespace.

use std::fmt;

use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use openehr_rm::v1_2::ehr::ehr::Ehr;
use openehr_rm::v1_2::ehr::ehr_status::EhrStatus;
use serde::Serialize;

use crate::cdr::composition::VersionUid;
use crate::views::composition::text;

/// The current `EHR_STATUS` as the page draws it (RM 1.2.0 ehr,
/// `EHR_STATUS`).
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// The version id, which a save names as the version it replaces.
    pub version: Option<String>,
    /// The version's trunk number.
    pub number: Option<u32>,
    /// `is_queryable`.
    pub queryable: bool,
    /// `is_modifiable`.
    pub modifiable: bool,
    /// Whether the status refers to a subject.
    pub has_subject: bool,
    /// The namespace of the subject reference.
    pub namespace: Option<String>,
    /// The name of `other_details`, `None` when the status has none.
    pub other_details: Option<String>,
}

impl fmt::Debug for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Status")
            .field("number", &self.number)
            .field("queryable", &self.queryable)
            .field("modifiable", &self.modifiable)
            .finish_non_exhaustive()
    }
}

impl From<&EhrStatus> for Status {
    fn from(status: &EhrStatus) -> Self {
        let version = status.uid.as_ref().map(|uid| uid.value().to_owned());
        // NOTE: openEHR BASE 1.2.0, OBJECT_VERSION_ID: a uid of another form has no
        // trunk number to show, and the page then writes the version without one.
        let number = version
            .as_deref()
            .and_then(|uid| uid.parse::<VersionUid>().ok())
            .and_then(|uid| uid.number());
        let reference = status.subject.external_ref.as_deref();
        let other_details = status.other_details.as_ref().map(|details| {
            let name = match details {
                ItemStructure::ItemList(list) => &list.name,
                ItemStructure::ItemSingle(single) => &single.name,
                ItemStructure::ItemTable(table) => &table.name,
                ItemStructure::ItemTree(tree) => &tree.name,
            };
            text(name).to_owned()
        });
        Self {
            version,
            number,
            queryable: status.is_queryable,
            modifiable: status.is_modifiable,
            has_subject: reference.is_some(),
            namespace: reference.map(|reference| reference.namespace.clone()),
            other_details,
        }
    }
}

/// The facts of the `EHR` the status belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EhrFacts {
    /// `time_created`, an ISO 8601 date and time.
    pub created: String,
    /// `system_id`, the system the EHR was created in.
    pub system: String,
}

impl From<&Ehr> for EhrFacts {
    fn from(ehr: &Ehr) -> Self {
        Self {
            created: ehr.time_created.value.clone(),
            system: ehr.system_id.value().to_owned(),
        }
    }
}
