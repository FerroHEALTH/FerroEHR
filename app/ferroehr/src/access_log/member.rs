// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The members of a grouped access record: one per EHR a request reached
//! when it reached several, each the EHR's own view of the request's one
//! entry.
//!
//! A request that reaches several EHRs writes one `ACCESS_LOG_ENTRY`, which
//! names no EHR, and one member per EHR, which names the EHR and its subject
//! of care and nothing else (EHDS Annex II 3.2, "every access event or group
//! of events", `docs/law/eu/ehds/text.html`). A member is a record of the log
//! with a position of its own, so its window's seal covers it, and it is
//! rendered as the entry with its own uid, EHR and subject, so each person's
//! trail and search find it as before (EHDS Art. 9(2)). How the group is
//! stored is our own design; the draft is FerroEHR's change proposal and no
//! openEHR release.

use openehr_rm::draft::access_log::access_log::access_log_entry::AccessLogEntry;
use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use openehr_rm::v1_2::data_types::basic::dv_identifier::DvIdentifier;

/// The tag a member's content digest starts with.
const DIGEST_TAG: &str = "ferroehr.access_log.member.v1";

/// The byte of a member uid that holds the RFC 9562 variant and FerroEHR's
/// own six-bit tag `101010`, so no other version 8 uid reads as a member's.
const TAG_BYTE: u8 = 0xAA;

/// The largest member position a uid holds: 48 bits.
const MAX_POSITION: i64 = (1 << 48) - 1;

/// One EHR a grouped record reached, as its writer knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// The EHR.
    pub ehr_id: uuid::Uuid,
    /// The subject of care of the EHR, when the drain found one.
    pub subject: Option<String>,
    /// The namespace of the subject's id, when stored.
    pub namespace: Option<String>,
    /// Whether the drain could not look the subject up.
    pub lookup_failed: bool,
}

impl Member {
    /// The content digest of this member of the group whose entry's uid is
    /// `group`: the SHA-256 of the tag, the group's uid, the EHR, the subject
    /// and its namespace and the lookup flag, each written as its length, a
    /// colon and its text on a line of its own, an absent one as `-`.
    ///
    /// The seal covers it with the member's position, so the member is bound
    /// to its group and its EHR.
    #[must_use]
    pub fn digest(&self, group: uuid::Uuid) -> [u8; 32] {
        use sha2::Digest as _;
        let mut hasher = sha2::Sha256::new();
        let mut field = |value: Option<&str>| match value {
            Some(text) => {
                hasher.update(text.len().to_string().as_bytes());
                hasher.update(b":");
                hasher.update(text.as_bytes());
                hasher.update(b"\n");
            }
            None => hasher.update(b"-\n"),
        };
        let mut group_text = uuid::Uuid::encode_buffer();
        let mut ehr_text = uuid::Uuid::encode_buffer();
        field(Some(DIGEST_TAG));
        field(Some(group.hyphenated().encode_lower(&mut group_text)));
        field(Some(self.ehr_id.hyphenated().encode_lower(&mut ehr_text)));
        field(self.subject.as_deref());
        field(self.namespace.as_deref());
        field(Some(if self.lookup_failed { "1" } else { "0" }));
        hasher.finalize().into()
    }

    /// `entry`, the member's record as its row renders it (the group's entry
    /// under the member's uid and EHR), with the member's subject of care
    /// and lookup flag in its access details, as the drain writes them for
    /// the entry of one EHR, and none of the facts the group read from every
    /// EHR it reached.
    ///
    /// The group's categories, origins, row counts, confidentiality and
    /// review level are read from the data of all its EHRs, so a member
    /// carries none of them: one person's record never shows what another's
    /// held (GDPR Art. 9(1), EHDS Art. 9(2)). The group keeps them (EHDS
    /// Annex II 3.2(c) and (e)).
    ///
    /// # Errors
    /// [`MemberError::Details`] when the entry's access details do not read.
    pub fn dressed(&self, mut entry: AccessLogEntry) -> Result<AccessLogEntry, MemberError> {
        entry.items = None;
        entry.outcome.delivered = None;
        entry.security_labels = None;
        entry.other_details = with_subject(entry.other_details.take(), self)?;
        Ok(entry)
    }
}

/// The members of a batch as the intake statement binds them, one array a
/// column, each member after its group's entry in the order served.
#[derive(Debug, Default)]
pub struct MemberColumns {
    /// The uid of each member's group entry, which joins it to its entry.
    pub groups: Vec<uuid::Uuid>,
    /// Each member's EHR.
    pub ehrs: Vec<uuid::Uuid>,
    /// Each member's subject of care.
    pub subjects: Vec<Option<String>>,
    /// The namespace of each subject.
    pub namespaces: Vec<Option<String>>,
    /// Whether each subject's lookup failed.
    pub failed: Vec<bool>,
    /// Each member's content digest.
    pub digests: Vec<Vec<u8>>,
}

impl MemberColumns {
    /// Adds `members`, the members of the group whose entry's uid is `group`.
    pub fn push(&mut self, group: uuid::Uuid, members: &[Member]) {
        for member in members {
            self.groups.push(group);
            self.ehrs.push(member.ehr_id);
            self.subjects.push(member.subject.clone());
            self.namespaces.push(member.namespace.clone());
            self.failed.push(member.lookup_failed);
            self.digests.push(member.digest(group).to_vec());
        }
    }

    /// Whether the batch carries no member.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }
}

/// Why a member could not be named or rendered.
#[derive(Debug, thiserror::Error)]
pub enum MemberError {
    /// A member's position is past what a uid holds.
    #[error("a member position is past 48 bits")]
    Position,
    /// The group's access details do not read.
    #[cfg(feature = "fhir")]
    #[error("a grouped entry's access details do not read")]
    Details(#[source] crate::access_log::details::DetailsError),
}

/// The uid of the member at `position` of the group whose entry's uid is
/// `group`: a version 8 UUID (RFC 9562 §5.8) holding the position in its first
/// 48 bits, FerroEHR's tag beside the variant, and the last seven bytes of the
/// group's uid, so the uid names its record and its group.
///
/// # Errors
/// [`MemberError::Position`] when `position` is negative or past 48 bits.
pub fn uid(group: uuid::Uuid, position: i64) -> Result<uuid::Uuid, MemberError> {
    if !(0..=MAX_POSITION).contains(&position) {
        return Err(MemberError::Position);
    }
    let mut bytes = [0_u8; 16];
    let at = position.to_be_bytes();
    bytes[..6].copy_from_slice(&at[2..]);
    bytes[6] = 0x80;
    bytes[8] = TAG_BYTE;
    bytes[9..].copy_from_slice(&group.as_bytes()[9..]);
    Ok(uuid::Uuid::from_bytes(bytes))
}

/// The position a member uid names, with the bytes of its group's uid it
/// holds; `None` for a uid that is no member's.
#[must_use]
pub fn position(uid: uuid::Uuid) -> Option<(i64, [u8; 7])> {
    let bytes = uid.as_bytes();
    if bytes[6] != 0x80 || bytes[7] != 0 || bytes[8] != TAG_BYTE {
        return None;
    }
    let mut at = [0_u8; 8];
    at[2..].copy_from_slice(&bytes[..6]);
    let mut group = [0_u8; 7];
    group.copy_from_slice(&bytes[9..]);
    Some((i64::from_be_bytes(at), group))
}

/// Whether `uid` is the uid of a member of the group whose uid is `group`.
#[must_use]
pub fn belongs(uid: uuid::Uuid, group: uuid::Uuid) -> bool {
    position(uid).is_some_and(|(_, tail)| tail == group.as_bytes()[9..])
}

/// The access details the group read from the data of all its EHRs, which
/// no member carries ([`Member::dressed`]).
#[cfg(feature = "fhir")]
const GROUP_FACTS: &[crate::access_log::details::Detail] = &[
    crate::access_log::details::Detail::ResultCount,
    crate::access_log::details::Detail::Origin,
    crate::access_log::details::Detail::OriginCount,
    crate::access_log::details::Detail::CategoryContent,
    crate::access_log::details::Detail::Review,
    crate::access_log::details::Detail::Summary,
    crate::access_log::details::Detail::Subject,
    crate::access_log::details::Detail::SubjectLookupFailed,
];

/// `details` without the group's facts ([`GROUP_FACTS`]), with the member's
/// subject of care and lookup flag added, as the drain writes them for the
/// entry of one EHR.
#[cfg(feature = "fhir")]
fn with_subject(
    details: Option<ItemStructure>,
    member: &Member,
) -> Result<Option<ItemStructure>, MemberError>
{
    use crate::access_log::details::{Detail, DetailsWriter};
    let mut tree = DetailsWriter::of(details).map_err(MemberError::Details)?;
    tree.remove(GROUP_FACTS);
    if let Some(subject) = &member.subject {
        tree.identifier(
            Detail::Subject,
            DvIdentifier {
                issuer: member.namespace.clone(),
                assigner: None,
                id: subject.clone(),
                r#type: None,
            },
        );
    }
    tree.flag(Detail::SubjectLookupFailed, member.lookup_failed);
    Ok(tree.finish())
}

/// `details` unchanged: without the `fhir` feature no entry carries access
/// details.
#[cfg(not(feature = "fhir"))]
fn with_subject(
    details: Option<ItemStructure>,
    _member: &Member,
) -> Result<Option<ItemStructure>, MemberError>
{
    Ok(details)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_member_uid_names_its_position_and_its_group() {
        let group = uuid::Uuid::now_v7();
        let member = uid(group, 0x0123_4567_89ab).expect("fits");
        assert_eq!(member.get_version_num(), 8);
        assert_eq!(member.get_variant(), uuid::Variant::RFC4122);
        assert_eq!(position(member).map(|(at, _)| at), Some(0x0123_4567_89ab));
        assert!(belongs(member, group));
        assert!(!belongs(member, uuid::Uuid::now_v7()));
        assert_eq!(position(group), None);
    }

    #[test]
    fn a_position_past_48_bits_names_no_member() {
        let group = uuid::Uuid::now_v7();
        assert!(uid(group, 1 << 48).is_err());
        assert!(uid(group, -1).is_err());
    }

    #[test]
    fn the_digest_binds_the_group_the_ehr_and_the_subject() {
        let group = uuid::Uuid::now_v7();
        let member = Member {
            ehr_id: uuid::Uuid::now_v7(),
            subject: Some("patient-1".to_owned()),
            namespace: None,
            lookup_failed: false,
        };
        let digest = member.digest(group);
        assert_ne!(digest, member.digest(uuid::Uuid::now_v7()));
        let other = Member {
            subject: Some("patient-2".to_owned()),
            ..member.clone()
        };
        assert_ne!(digest, other.digest(group));
        let failed = Member {
            lookup_failed: true,
            ..member.clone()
        };
        assert_ne!(digest, failed.digest(group));
    }
}
