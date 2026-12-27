// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The members of a grouped access record, one per EHR or party.
//!
//! A request that reached several has one per EHR, and one that served several
//! has one per party, each the EHR's or the party's own view of the request's
//! one entry.
//!
//! A request that reaches several EHRs writes one `ACCESS_LOG_ENTRY`, which
//! names no EHR, and one member per EHR, which names the EHR, its subject of
//! care, and the categories and count of the data the request served from it
//! (EHDS Annex II 3.2, "every access event or group of events", and 3.2(c),
//! `docs/law/eu/ehds/text.html`). A request that serves several parties of the
//! demographic model writes the same, each member naming the party, and a
//! `PERSON` as its own subject, so a person without an EHR finds the access
//! too. A member is a record of the log
//! with a position of its own, so its window's seal covers it, and it is
//! rendered as the entry with its own uid, EHR and subject, so each person's
//! trail and search find it as before (EHDS Art. 9(2)). How the group is
//! stored is our own design; the draft is FerroEHR's change proposal and no
//! openEHR release.

use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_rm::draft::access_control::terminology::Term as _;
use openehr_rm::draft::access_control::terminology::log::Outcome;
use openehr_rm::draft::access_log::access_log::access_log_entry::AccessLogEntry;
use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;

/// The tag a member's content digest starts with.
const DIGEST_TAG: &str = "ferroehr.access_log.member.v1";

/// The tag the content digest of a member that names a party starts with.
const PARTY_DIGEST_TAG: &str = "ferroehr.access_log.member.party.v1";

/// The tag a member's token key starts with.
const TOKEN_TAG: &str = "ferroehr.access_log.member.tokens.v1";

/// The tag the token key of a member that names a party starts with.
const PARTY_TOKEN_TAG: &str = "ferroehr.access_log.member.party.tokens.v1";

/// The byte of a member uid that holds the RFC 9562 variant and FerroEHR's
/// own six-bit tag `101010`, so no other version 8 uid reads as a member's.
const TAG_BYTE: u8 = 0xAA;

/// The class an EHR is named by as an accessed item.
const EHR: &str = "EHR";

/// The largest member position a uid holds: 48 bits.
const MAX_POSITION: i64 = (1 << 48) - 1;

/// The RM class of a demographic object an access served.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PartyClass {
    /// `AGENT`.
    Agent,
    /// `GROUP`.
    Group,
    /// `ORGANISATION`.
    Organisation,
    /// `PERSON`, who is the subject of care of the access.
    Person,
    /// `ROLE`.
    Role,
    /// `PARTY_RELATIONSHIP`, which is no party but is served as one.
    PartyRelationship,
    /// A party whose class the store does not hold, by its abstract class.
    Party,
}

impl PartyClass {
    /// Every class.
    const ALL: [Self; 7] = [
        Self::Agent,
        Self::Group,
        Self::Organisation,
        Self::Person,
        Self::Role,
        Self::PartyRelationship,
        Self::Party,
    ];

    /// The RM class name, as a member's row keeps it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "AGENT",
            Self::Group => "GROUP",
            Self::Organisation => "ORGANISATION",
            Self::Person => "PERSON",
            Self::Role => "ROLE",
            Self::PartyRelationship => "PARTY_RELATIONSHIP",
            Self::Party => "PARTY",
        }
    }

    /// The class the RM class name `name` names; `None` for another.
    #[must_use]
    pub fn of_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|class| class.as_str() == name)
    }
}

/// What a member records the access to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// An EHR.
    Ehr(uuid::Uuid),
    /// A party, by its container and class.
    Party(uuid::Uuid, PartyClass),
}

impl Target {
    /// The id of the EHR, or of the party's container.
    #[must_use]
    pub const fn id(self) -> uuid::Uuid {
        match self {
            Self::Ehr(id) | Self::Party(id, _) => id,
        }
    }

    /// The class of the party; `None` for an EHR.
    #[must_use]
    pub const fn party_class(self) -> Option<PartyClass> {
        match self {
            Self::Ehr(_) => None,
            Self::Party(_, class) => Some(class),
        }
    }
}

/// One EHR or party a grouped record reached, as its writer knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// The EHR or the party.
    pub target: Target,
    /// The subject of care: of the EHR, when the drain found one, or the
    /// `PERSON` the member names.
    pub subject: Option<String>,
    /// The namespace of the subject's id, when stored.
    pub namespace: Option<String>,
    /// Whether the drain could not look the subject up.
    pub lookup_failed: bool,
    /// How many records the request served from the EHR, when it counted
    /// them.
    pub result_count: Option<u64>,
    /// What the classifier was given of the data the request served from the
    /// EHR, as the JSON the `category content` detail holds; `None` when it
    /// served no clinical content.
    pub categories: Option<String>,
}

impl Member {
    /// The content digest of this member of the group whose entry's uid is
    /// `group`, recorded at `time`: the SHA-256 of the tag, the group's uid,
    /// the time, the EHR, the subject and its namespace, the lookup flag, the
    /// result count and the category content, each written as its length, a
    /// colon and its text on a line of its own, an absent one as `-`. A
    /// member that names a party has a tag of its own, and the class and the
    /// id of the party in place of the EHR.
    ///
    /// The seal covers it with the member's position, so the member is bound
    /// to its group, the time every reader orders it by, its EHR and the facts
    /// of the data it served.
    #[must_use]
    pub fn digest(&self, group: uuid::Uuid, time: jiff::Timestamp) -> [u8; 32] {
        let mut group_text = uuid::Uuid::encode_buffer();
        self.hashed(&[
            match self.target {
                Target::Ehr(_) => DIGEST_TAG,
                Target::Party(..) => PARTY_DIGEST_TAG,
            }
            .as_bytes(),
            group.hyphenated().encode_lower(&mut group_text).as_bytes(),
            time.to_string().as_bytes(),
        ])
    }

    /// The key a writer keeps this member's search tokens by, the member of
    /// a group whose entry's token key is `group`
    /// ([`crate::access_log::intake::IntakeEntry::token_key`]): the SHA-256
    /// of the tag, the group's key and the member's facts, written as
    /// [`Self::digest`] writes them. The tokens of the member's rendering
    /// depend on nothing else.
    #[must_use]
    pub fn token_key(&self, group: &[u8; 32]) -> [u8; 32] {
        let tag = match self.target {
            Target::Ehr(_) => TOKEN_TAG,
            Target::Party(..) => PARTY_TOKEN_TAG,
        };
        self.hashed(&[tag.as_bytes(), group])
    }

    /// The SHA-256 of `head` and this member's facts, each written as its
    /// length in decimal, a colon and its bytes on a line of its own, an
    /// absent one as `-`.
    fn hashed(&self, head: &[&[u8]]) -> [u8; 32] {
        use sha2::Digest as _;
        let mut hasher = sha2::Sha256::new();
        let mut field = |value: Option<&[u8]>| match value {
            Some(bytes) => {
                let mut length = [0_u8; 20];
                hasher.update(decimal(
                    u64::try_from(bytes.len()).unwrap_or(u64::MAX),
                    &mut length,
                ));
                hasher.update(b":");
                hasher.update(bytes);
                hasher.update(b"\n");
            }
            None => hasher.update(b"-\n"),
        };
        let mut target_text = uuid::Uuid::encode_buffer();
        let mut count = [0_u8; 20];
        for bytes in head {
            field(Some(bytes));
        }
        if let Some(class) = self.target.party_class() {
            field(Some(class.as_str().as_bytes()));
        }
        field(Some(
            self.target
                .id()
                .hyphenated()
                .encode_lower(&mut target_text)
                .as_bytes(),
        ));
        field(self.subject.as_deref().map(str::as_bytes));
        field(self.namespace.as_deref().map(str::as_bytes));
        field(Some(if self.lookup_failed { b"1" } else { b"0" }));
        field(self.result_count.map(|served| decimal(served, &mut count)));
        field(self.categories.as_deref().map(str::as_bytes));
        hasher.finalize().into()
    }

    /// `entry`, the member's record as its row renders it: the group's entry
    /// as the access to the member's EHR or party that the request served, as
    /// [`crate::access_log::entry::entry_of`] writes the read of one EHR (the
    /// EHR or the party as its item and its resource, read and not executed),
    /// with the member's subject of care, lookup flag, result count and
    /// category content in its access details, and none of the facts the group
    /// read from every EHR it reached or of the object it addressed.
    ///
    /// The group's categories, origins, row counts and review level are read
    /// from all its EHRs, so a member carries its own count and categories:
    /// one person's record never shows what another's held (GDPR Art. 9(1),
    /// EHDS Art. 9(2)) and says what was read of theirs (Annex II 3.2(c)).
    ///
    /// # Errors
    /// [`MemberError::Details`] when the entry's access details do not read.
    pub fn dressed(self, mut entry: AccessLogEntry) -> Result<AccessLogEntry, MemberError> {
        let addressed = entry.ehr_id.take();
        let (class, id) = match self.target {
            Target::Ehr(ehr) => (EHR, ehr),
            Target::Party(party, class) => (class.as_str(), party),
        };
        let id = match addressed {
            Some(own) if matches!(own.value().parse::<uuid::Uuid>(), Ok(own) if own == id) => own,
            _ => HierObjectId::from(id),
        };
        let delivered = Outcome::Granted.is(&entry.outcome.result);
        let mut items = entry.items.take().unwrap_or_default();
        items.clear();
        items.push(crate::access_log::entry::read_item(
            class,
            id.value(),
            delivered,
        ));
        entry.items = Some(items);
        // NOTE: our own design, a party is in no EHR, so its member names none.
        entry.ehr_id = matches!(self.target, Target::Ehr(_)).then_some(id);
        entry.outcome.delivered = None;
        if let Some(query) = entry.query.as_mut() {
            query.rows = None;
        }
        entry.security_labels = None;
        entry.other_details = with_subject(entry.other_details.take(), self)?;
        Ok(entry)
    }
}

/// `value` in decimal digits, written into the start of `buffer`.
fn decimal(value: u64, buffer: &mut [u8; 20]) -> &[u8] {
    let mut rest: &mut [u8] = buffer;
    // NOTE: a u64 has at most 20 decimal digits, so the write into 20 bytes cannot fail
    // (<https://doc.rust-lang.org/std/io/trait.Write.html#impl-Write-for-%26mut+%5Bu8%5D>).
    let _written = std::io::Write::write_fmt(&mut rest, format_args!("{value}"));
    let left = rest.len();
    let (digits, _) = buffer.split_at(buffer.len().saturating_sub(left));
    digits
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
/// `group`.
///
/// It is a version 8 UUID (RFC 9562 §5.8) holding the position in its first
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

/// The access details a member does not keep from its group
/// ([`Member::dressed`]): the facts the group read from the data of all its
/// EHRs, its subject, and the action, object and EHR of the statement, which
/// the member states as the read of its own EHR.
#[cfg(feature = "fhir")]
const GROUP_FACTS: &[crate::access_log::details::Detail] = &[
    crate::access_log::details::Detail::EventAction,
    crate::access_log::details::Detail::EhrId,
    crate::access_log::details::Detail::ObjectId,
    crate::access_log::details::Detail::ResultCount,
    crate::access_log::details::Detail::Origin,
    crate::access_log::details::Detail::OriginCount,
    crate::access_log::details::Detail::CategoryContent,
    crate::access_log::details::Detail::Review,
    crate::access_log::details::Detail::Summary,
    crate::access_log::details::Detail::Subject,
    crate::access_log::details::Detail::SubjectLookupFailed,
];

/// `details` without the group's facts ([`GROUP_FACTS`]), with the class of
/// the member's object, its subject of care, lookup flag, result count and
/// category content added, as the drain writes them for the entry of one EHR.
#[cfg(feature = "fhir")]
fn with_subject(
    details: Option<ItemStructure>,
    member: Member,
) -> Result<Option<ItemStructure>, MemberError> {
    use crate::access_log::details::{Detail, DetailsWriter};
    use crate::system_log::event::ObjectClass;
    use openehr_rm::v1_2::data_types::basic::dv_identifier::DvIdentifier;
    let mut tree = DetailsWriter::of(details).map_err(MemberError::Details)?;
    tree.remove(GROUP_FACTS);
    let object = match member.target {
        Target::Ehr(_) => ObjectClass::Ehr,
        Target::Party(..) => {
            // NOTE: the access_log_details archetype, id20 is written only where the domain is
            // not the resource class's own, which a party's always is.
            tree.remove(&[Detail::Domain]);
            ObjectClass::Demographic
        }
    };
    tree.retext(
        Detail::ResourceClass,
        crate::system_log::store::resource_class(object),
    );
    if let Some(subject) = member.subject {
        tree.identifier(
            Detail::Subject,
            DvIdentifier {
                issuer: member.namespace,
                assigner: None,
                id: subject,
                r#type: None,
            },
        );
    }
    tree.flag(Detail::SubjectLookupFailed, member.lookup_failed);
    tree.count(Detail::ResultCount, member.result_count);
    tree.json(Detail::CategoryContent, member.categories);
    Ok(tree.finish())
}

/// `details` unchanged: without the `fhir` feature no entry carries access
/// details.
#[cfg(not(feature = "fhir"))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the fhir build's rewrite of the details can fail, and both builds share the call"
)]
fn with_subject(
    details: Option<ItemStructure>,
    _member: Member,
) -> Result<Option<ItemStructure>, MemberError> {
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
    fn the_digest_binds_the_group_the_time_the_ehr_the_subject_and_the_facts() {
        let group = uuid::Uuid::now_v7();
        let at = jiff::Timestamp::now();
        let member = Member {
            target: Target::Ehr(uuid::Uuid::now_v7()),
            subject: Some("patient-1".to_owned()),
            namespace: None,
            lookup_failed: false,
            result_count: Some(1),
            categories: Some("{\"written\":false}".to_owned()),
        };
        let digest = member.digest(group, at);
        assert_ne!(digest, member.digest(uuid::Uuid::now_v7(), at));
        assert_ne!(
            digest,
            member.digest(group, at + jiff::SignedDuration::from_micros(1))
        );
        let other = Member {
            subject: Some("patient-2".to_owned()),
            ..member.clone()
        };
        assert_ne!(digest, other.digest(group, at));
        let failed = Member {
            lookup_failed: true,
            ..member.clone()
        };
        assert_ne!(digest, failed.digest(group, at));
        let counted = Member {
            result_count: Some(2),
            ..member.clone()
        };
        assert_ne!(digest, counted.digest(group, at));
        let classified = Member {
            categories: None,
            ..member.clone()
        };
        assert_ne!(digest, classified.digest(group, at));
    }

    /// A member that names an EHR digests as it did before a member could name
    /// a party, so every stored one still verifies; the value is the SHA-256 of
    /// the lines the digest's documentation gives, computed apart.
    #[test]
    fn a_member_of_an_ehr_keeps_the_digest_it_was_stored_with() {
        use sha2::Digest as _;
        let (group, ehr) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
        let at = jiff::Timestamp::now();
        let member = Member {
            target: Target::Ehr(ehr),
            subject: Some("patient-1".to_owned()),
            namespace: Some("local".to_owned()),
            lookup_failed: false,
            result_count: Some(12),
            categories: None,
        };
        let line = |text: &str| format!("{}:{text}\n", text.len());
        let text = [
            line("ferroehr.access_log.member.v1"),
            line(&group.to_string()),
            line(&at.to_string()),
            line(&ehr.to_string()),
            line("patient-1"),
            line("local"),
            line("0"),
            line("12"),
            "-\n".to_owned(),
        ]
        .concat();
        let expected: [u8; 32] = sha2::Sha256::digest(text.as_bytes()).into();
        assert_eq!(member.digest(group, at), expected);
    }

    #[test]
    fn the_digest_and_the_token_key_bind_the_party_and_its_class() {
        let (group, id) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
        let at = jiff::Timestamp::now();
        let of = |target| Member {
            target,
            subject: None,
            namespace: None,
            lookup_failed: false,
            result_count: None,
            categories: None,
        };
        let person = of(Target::Party(id, PartyClass::Person));
        for other in [
            Target::Ehr(id),
            Target::Party(id, PartyClass::Role),
            Target::Party(uuid::Uuid::now_v7(), PartyClass::Person),
        ] {
            assert_ne!(person.digest(group, at), of(other).digest(group, at));
            assert_ne!(person.token_key(&[7; 32]), of(other).token_key(&[7; 32]));
        }
    }

    #[test]
    fn a_class_reads_back_by_its_name() {
        for class in PartyClass::ALL {
            assert_eq!(PartyClass::of_name(class.as_str()), Some(class));
        }
        assert_eq!(PartyClass::of_name("EHR"), None);
    }

    #[test]
    fn the_token_key_binds_the_group_key_and_the_facts_and_nothing_else() {
        let member = Member {
            target: Target::Ehr(uuid::Uuid::now_v7()),
            subject: Some("patient-1".to_owned()),
            namespace: None,
            lookup_failed: false,
            result_count: Some(12),
            categories: None,
        };
        let group = [7_u8; 32];
        assert_eq!(member.token_key(&group), member.clone().token_key(&group));
        assert_ne!(member.token_key(&group), member.token_key(&[8_u8; 32]));
        let counted = Member {
            result_count: Some(21),
            ..member.clone()
        };
        assert_ne!(member.token_key(&group), counted.token_key(&group));
    }

    #[test]
    fn a_count_is_written_in_decimal() {
        let mut buffer = [0_u8; 20];
        assert_eq!(decimal(0, &mut buffer), b"0");
        assert_eq!(decimal(120, &mut buffer), b"120");
        assert_eq!(decimal(u64::MAX, &mut buffer), b"18446744073709551615");
    }
}
