// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The budget of every hot path (#6007): per request, the representation
//! changes it makes, the allocations of the thread that drives it, its round
//! trips, the statements `PostgreSQL` runs nested in them and the write-ahead
//! log they write, over the assembled router with the access evaluator, the
//! audit drain and the local access log.
//!
//! The paths are the commit of a COMPOSITION in canonical JSON, canonical XML
//! and FLAT, its read in the same three formats, the EHR read, a single-EHR
//! and a population AQL query, a population `matches` over a value list
//! (#6084), a demographic population query (#6087), an ITI-81 page and a
//! party read, all over the
//! IPS composition (128 KB, 402 node rows), and the commit of that composition
//! as a CONTRIBUTION, its read at an instant, the `EHR_STATUS` commit and read,
//! the commit of a PERSON, plain and with ordinal and scale values, the
//! update and the delete of a COMPOSITION, the directory writes, and the
//! update and the delete of a PERSON and the create of an ORGANISATION,
//! GROUP, ROLE and AGENT (#6257), and the rest of the cdr-benchmark mix: the
//! commit and read in STRUCTURED, the CONTRIBUTION read, the `EHR_STATUS`
//! read at an instant and the directory read (#6239).
//!
//! The conversions are the `trace` events under
//! [`openehr_its::conversion::TARGET`]: the codec entry points record each
//! one, and the server records the changes it makes itself
//! (`ferroehr::telemetry::conversion`). The allocations are counted on the
//! thread that polls the request, so the audit runtime's threads do not
//! count; the peak is the most the request held at once. The allocations
//! are judged per request over the measured window
//! ([`Measure::per_request`]) and on the least request ([`Measure::least`]),
//! the peak on the lower-quartile request ([`Measure::low`]). The domain
//! pools hold one warm connection each and the caches' upkeep runs off the
//! request ([`settle`]), so each request meets the same state.
//!
//! The bytes a request moves over the database wire are counted on their own
//! run, through a relay that splits the protocol messages by statement
//! ([`super::wire`], #6244), and held to its [`Budget`] `wire` ceiling.
//!
//! Each figure is held to the ceiling [`BUDGETS`] names: a measured figure
//! plus a small margin. A ceiling only ever comes down, on an owner decision. No openEHR spec governs the cost of a
//! request: our own design.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{self, Poll};

use axum::Router;
use axum::body::Body;
use http::{HeaderMap, Request, StatusCode, header};
use http_body_util::BodyExt as _;
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt as _;
use tracing::Instrument as _;
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, SubscriberExt as _};
use tracing_subscriber::registry::LookupSpan;

use ferroehr::db::domain::{Domain, DomainPools};

use super::{background, counted, drained};
use crate::access_evaluator_http::{credential, ehr_with_composition};
use crate::common::{self, BASE, FHIR};

/// The measured requests of each path that writes.
pub(super) const REQUESTS: u64 = 10;

/// The measured requests of each path that only reads: it writes no
/// fixture, so a longer window leaves every other path's data as it is, and
/// it holds enough requests that one meets no read-buffer step (#6736).
const READS: u64 = 15;

/// The requests of each path sent before the measured ones.
pub(super) const WARM: u64 = 3;

/// The requests of each path that write a fixture of their own, the warm
/// ones with the measured ones of either window ([`super::planning`]).
const FIXTURES: u64 = WARM + super::planning::REQUESTS;

/// The EHRs the paths spread over, each with one IPS composition.
const EHRS: usize = 5;

/// The pages [`World::page`] reads before the records [`Path::Iti81`] serves
/// end, each writing one of them.
const PAGE_OWN: usize = 10;

/// The pause before each measured request, several runs of the caches'
/// upkeep task ([`ferroehr::service::upkeep::EVERY`]), so every request meets
/// each cache with the previous request's pending work applied.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(400);

/// The span each measured request runs in.
const PATH_SPAN: &str = "hot_path_budget_request";

/// The prefix of the conversions that render the access record, which the
/// audit lane owns and the path's own budget leaves out.
const AUDIT: &str = "audit_";

/// The canonical JSON media type.
const JSON: &str = "application/json";
/// The canonical XML media type.
const XML: &str = "application/xml";
/// The FLAT media type (ITS-REST `Resources.md` §Simplified Formats).
const FLAT: &str = "application/openehr.wt.flat+json";
/// The STRUCTURED media type (ITS-REST `Resources.md` §Simplified Formats).
const STRUCTURED: &str = "application/openehr.wt.structured+json";

/// A hot path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Path {
    CommitJson,
    CommitXml,
    CommitFlat,
    ReadJson,
    ReadXml,
    ReadFlat,
    EhrRead,
    AqlSingle,
    AqlPopulation,
    AqlMatches,
    AqlParty,
    Iti81,
    PartyRead,
    CommitContribution,
    ReadAtTime,
    CommitStatus,
    ReadStatus,
    CommitParty,
    CommitPartyScored,
    ReadVersion,
    CommitUpdate,
    CommitDelete,
    DirectoryCreate,
    DirectoryUpdate,
    DirectoryDelete,
    PartyUpdate,
    PartyDelete,
    CommitOrganisation,
    CommitGroup,
    CommitRole,
    CommitAgent,
    /// The IPS commit with an `episode` element of another terminology in its
    /// `other_context`, the unplaced twin of [`Path::CommitPlaced`].
    CommitTwin,
    /// The IPS commit placed in one episode of care (#6413).
    CommitPlaced,
    EhrCreate,
    EhrDelete,
    TemplateRead,
    TemplateExample,
    QueryStore,
    QueryGet,
    QueryList,
    QueryRun,
    /// The IPS commit in the STRUCTURED format.
    CommitStructured,
    /// The IPS read in the STRUCTURED format.
    ReadStructured,
    /// A CONTRIBUTION read by its uid.
    ContributionRead,
    /// An `EHR_STATUS` read at an instant.
    ReadStatusAtTime,
    /// A directory read.
    DirectoryRead,
    /// The CONTRIBUTION commit answered with the CONTRIBUTION
    /// (`return=representation`, #7742).
    CommitContributionRepresentation,
    /// The demographic CONTRIBUTION commit of one `PERSON`, answered with the
    /// CONTRIBUTION (`return=representation`, #7749).
    CommitPartyContribution,
}

impl Path {
    pub(super) const ALL: [Self; 46] = [
        Self::CommitJson,
        Self::CommitXml,
        Self::CommitFlat,
        Self::ReadJson,
        Self::ReadXml,
        Self::ReadFlat,
        Self::EhrRead,
        Self::AqlSingle,
        Self::AqlPopulation,
        Self::AqlMatches,
        Self::AqlParty,
        Self::Iti81,
        Self::PartyRead,
        Self::CommitContribution,
        Self::ReadAtTime,
        Self::CommitStatus,
        Self::ReadStatus,
        Self::CommitParty,
        Self::CommitPartyScored,
        Self::ReadVersion,
        Self::CommitUpdate,
        Self::CommitDelete,
        Self::DirectoryCreate,
        Self::DirectoryUpdate,
        Self::DirectoryDelete,
        Self::PartyUpdate,
        Self::PartyDelete,
        Self::CommitOrganisation,
        Self::CommitGroup,
        Self::CommitRole,
        Self::CommitAgent,
        Self::EhrCreate,
        Self::EhrDelete,
        Self::TemplateRead,
        Self::TemplateExample,
        Self::QueryStore,
        Self::QueryGet,
        Self::QueryList,
        Self::QueryRun,
        Self::CommitStructured,
        Self::ReadStructured,
        Self::ContributionRead,
        Self::ReadStatusAtTime,
        Self::DirectoryRead,
        Self::CommitContributionRepresentation,
        Self::CommitPartyContribution,
    ];

    /// The measured requests of the path: [`READS`] for a read, else
    /// [`REQUESTS`].
    fn requests(self) -> u64 {
        match self {
            Self::ReadJson
            | Self::ReadXml
            | Self::ReadFlat
            | Self::EhrRead
            | Self::AqlSingle
            | Self::AqlPopulation
            | Self::AqlMatches
            | Self::AqlParty
            | Self::Iti81
            | Self::PartyRead
            | Self::ReadAtTime
            | Self::ReadStatus
            | Self::ReadVersion
            | Self::TemplateRead
            | Self::TemplateExample
            | Self::QueryGet
            | Self::QueryList
            | Self::QueryRun
            | Self::ReadStructured
            | Self::ContributionRead
            | Self::ReadStatusAtTime
            | Self::DirectoryRead => READS,
            _ => REQUESTS,
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::CommitJson => "commit JSON",
            Self::CommitXml => "commit XML",
            Self::CommitFlat => "commit FLAT",
            Self::ReadJson => "read JSON",
            Self::ReadXml => "read XML",
            Self::ReadFlat => "read FLAT",
            Self::EhrRead => "EHR read",
            Self::AqlSingle => "single-EHR AQL",
            Self::AqlPopulation => "population AQL",
            Self::AqlMatches => "population AQL matches",
            Self::AqlParty => "demographic AQL",
            Self::Iti81 => "ITI-81 page",
            Self::PartyRead => "party read",
            Self::CommitContribution => "contribution commit",
            Self::ReadAtTime => "read at time",
            Self::CommitStatus => "EHR_STATUS commit",
            Self::ReadStatus => "EHR_STATUS read",
            Self::CommitParty => "party commit",
            Self::CommitPartyScored => "party commit with scores",
            Self::ReadVersion => "read JSON from the version copy",
            Self::CommitUpdate => "update JSON",
            Self::CommitDelete => "delete",
            Self::DirectoryCreate => "directory create",
            Self::DirectoryUpdate => "directory update",
            Self::DirectoryDelete => "directory delete",
            Self::PartyUpdate => "party update",
            Self::PartyDelete => "party delete",
            Self::CommitOrganisation => "ORGANISATION commit",
            Self::CommitGroup => "GROUP commit",
            Self::CommitRole => "ROLE commit",
            Self::CommitAgent => "AGENT commit",
            Self::CommitTwin => "commit JSON, unplaced twin",
            Self::CommitPlaced => "commit JSON, placed",
            Self::EhrCreate => "EHR create",
            Self::EhrDelete => "EHR delete (admin)",
            Self::TemplateRead => "template read",
            Self::TemplateExample => "template example",
            Self::QueryStore => "stored query store",
            Self::QueryGet => "stored query read",
            Self::QueryList => "stored query list",
            Self::QueryRun => "stored query run",
            Self::CommitStructured => "commit STRUCTURED",
            Self::ReadStructured => "read STRUCTURED",
            Self::ContributionRead => "contribution read",
            Self::ReadStatusAtTime => "EHR_STATUS read at time",
            Self::DirectoryRead => "directory read",
            Self::CommitContributionRepresentation => "contribution commit, representation",
            Self::CommitPartyContribution => "demographic contribution commit, representation",
        }
    }
}

/// The ceilings of one path, per request.
struct Budget {
    path: Path,
    conversions: u64,
    /// The allocations of the window's least request.
    least: u64,
    allocations: u64,
    peak_bytes: u64,
    round_trips: u64,
    /// The connections the path checks out of a pool, each given back with
    /// sqlx's release ping, a round trip no `sqlx::query` event counts (#7533).
    pings: u64,
    nested: u64,
    /// The `pg_notify` calls, top-level or nested.
    notifies: u64,
    wal: u64,
    /// The bytes the path may move over the database wire per request, both
    /// directions together, as [`every_hot_path_stays_within_its_wire_budget`]
    /// counts them (#6244). Each path binds the facts snapshot, counted as 4
    /// bytes (#6462).
    wire: u64,
}

/// The ceilings by path (#6007, #6638): each figure as measured on Linux, the
/// least request exact, the window average at most 60, the peak 64 KiB and
/// the WAL 16 bytes above the most of two runs, the stored body left out of
/// it (#7324): an access record's GIN entry lands on its pending page or on a
/// new one, which moves a path's figure by a few dozen bytes (#7552).
// NOTE: our own design (#6736), the least request of an aligned window is the gate; the window
// average is a coarse guard (#6238).
// NOTE: owner approval of 2026-11-30 (#6851), the access fences raise the party and ROLE commit
// round trips to their measured counts, and the guarded writes' wire to 15 bytes above their own.
// NOTE: our own design (#7001), the party, demographic AQL and ITI-81 wire ceilings come down to
// 15 bytes above their measured figures, the margin of the approval above.
// NOTE: owner approval of 2026-12-02 (#6838), a riding commit's gate read calls the party door,
// one nested statement more, and sends no party read of its own.
// NOTE: owner-delegated approval of 2026-12-06 (#7104), an EHR create and a stored query store
// ride as #6838's commits do: one nested statement more and one party read fewer.
// NOTE: our own design (#7533), the release pings are exact, as Linux and macOS count them alike.
// NOTE: owner decision of 2026-12-12 (#7552), the WAL of a path that writes an access record
// counts the record's whole write, its row and its search indexes, at the measured figure.
// NOTE: owner-delegated decision of 2026-12-14 (#7212), the template example and the stored query
// read and list carry the party door's call, one nested statement, for one round trip fewer.
// NOTE: owner-delegated decision of 2026-12-21 (#7745), the CONTRIBUTION read carries the party
// door's call, one nested statement, for one round trip fewer.
// NOTE: owner decision of 2026-12-16 (#7667), the ITI-81 least allocations rise to Linux's figure.
// NOTE: owner decision of 2026-12-13 (#7611), a window measures its costs with the
// `sqlx::query` events off, as a server pays them, and its round trips in a pass of their own.
// NOTE: our own design (#7664), a plain COMPOSITION create reads no gate read, one round trip
// fewer.
// NOTE: owner decision of 2026-12-15 (#7559), the stored query store wire and list WAL stay above
// their earlier ceilings, at the slimmed system record's figures (#7710).
// NOTE: our own design (#7721), the access record's token check locks no row, so each path that
// writes one comes down by the 54 WAL bytes of the lock, the population AQLs and update by 46.
// NOTE: owner decision of 2026-12-20 (#7757), the paths whose ceilings undercounted posting-list
// inserts or same-page updates rise to their pg19 measure, with no margin.
// NOTE: owner decision of 2026-12-21 (#7757), the 26 least allocations the one-fill epoch bag puts
// one above their ceilings rise to that measure, with no margin.
// NOTE: owner decision of 2026-12-21 (#7757), the IPS commit and EHR_STATUS commit WAL ceilings
// take their measure once a leaf split counts as the leaf insert it carries, with no margin.
// NOTE: owner decision of 2026-12-21 (#7828 comment 7908764968), the EHR delete (admin) and
// EHR_STATUS read at time least allocations rise to 650 and 716 while #7828 makes them steady.
const BUDGETS: [Budget; 46] = [
    Budget {
        path: Path::CommitJson,
        conversions: 5,
        // NOTE: our own design (#6074), binding the held facts snapshot adds an allocation.
        least: 13_867,
        allocations: 13_926,
        peak_bytes: 1_189_921,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 162_308,
        wire: 85_258,
    },
    Budget {
        path: Path::CommitXml,
        conversions: 5,
        least: 34_661,
        allocations: 34_720,
        peak_bytes: 1_192_223,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 162_308,
        wire: 85_258,
    },
    Budget {
        path: Path::CommitFlat,
        conversions: 5,
        least: 26_559,
        allocations: 26_618,
        peak_bytes: 1_255_562,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 162_306,
        wire: 85_247,
    },
    Budget {
        path: Path::ReadJson,
        conversions: 0,
        least: 778,
        allocations: 840,
        // NOTE: our own design (#6736), the aligned read buffer holds 64 KiB regions.
        peak_bytes: 196_779,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 1206,
        wire: 15_339,
    },
    Budget {
        path: Path::ReadXml,
        conversions: 0,
        least: 778,
        allocations: 1_802,
        // NOTE: our own design (#6736), the aligned read buffer holds 64 KiB regions.
        peak_bytes: 197_847,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 1206,
        wire: 15_339,
    },
    Budget {
        path: Path::ReadFlat,
        conversions: 0,
        least: 779,
        allocations: 2_050,
        // NOTE: our own design (#6736), the aligned read buffer holds 64 KiB regions.
        peak_bytes: 173_807,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 1206,
        wire: 15_339,
    },
    Budget {
        path: Path::EhrRead,
        conversions: 1,
        least: 633,
        allocations: 692,
        peak_bytes: 79_269,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 998,
        wire: 974,
    },
    Budget {
        path: Path::AqlSingle,
        conversions: 2,
        // NOTE: owner ruling of 2026-11-30 on #6839, the served-facts wrapper adds six allocations.
        least: 1_624,
        allocations: 1708,
        peak_bytes: 118_273,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 2492,
        wire: 3645,
    },
    Budget {
        path: Path::AqlPopulation,
        conversions: 2,
        least: 1_138,
        allocations: 1_197,
        peak_bytes: 146_256,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 4842,
        wire: 2063,
    },
    Budget {
        path: Path::Iti81,
        conversions: 0,
        least: 6_549,
        allocations: 6_586,
        peak_bytes: 573_422,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 902,
        wire: 20_647,
    },
    Budget {
        path: Path::PartyRead,
        conversions: 0,
        least: 521,
        allocations: 581,
        peak_bytes: 78_848,
        round_trips: 2,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 1013,
        wire: 2420,
    },
    Budget {
        path: Path::CommitContribution,
        conversions: 6,
        least: 14_052,
        allocations: 14_111,
        peak_bytes: 1_309_850,
        round_trips: 2,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 162_667,
        // NOTE: our own design (#6989), 15 bytes above the 201,007 every request measures once the
        // fence copier's round counts apart, the guarded writes' margin of the owner approval above.
        wire: 85_686,
    },
    Budget {
        path: Path::ReadAtTime,
        conversions: 0,
        least: 791,
        allocations: 851,
        peak_bytes: 196_735,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 1206,
        wire: 15_370,
    },
    Budget {
        path: Path::CommitStatus,
        conversions: 4,
        least: 1_009,
        allocations: 1_068,
        peak_bytes: 147_242,
        round_trips: 2,
        pings: 1,
        nested: 1,
        notifies: 1,
        wal: 3828,
        wire: 3267,
    },
    Budget {
        path: Path::ReadStatus,
        conversions: 0,
        least: 698,
        allocations: 757,
        peak_bytes: 80_973,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 1126,
        wire: 2074,
    },
    Budget {
        path: Path::CommitParty,
        conversions: 8,
        least: 1_209,
        allocations: 1_269,
        peak_bytes: 125_972,
        // NOTE: our own design (#6252, #6633), 2 policy reads, 3 binding triggers, 2 token calls.
        round_trips: 7,
        pings: 4,
        nested: 4,
        notifies: 0,
        wal: 5193,
        wire: 5373,
    },
    Budget {
        path: Path::AqlMatches,
        conversions: 2,
        least: 2_306,
        allocations: 2_365,
        peak_bytes: 192_267,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 5938,
        wire: 11_798,
    },
    Budget {
        path: Path::AqlParty,
        conversions: 2,
        least: 1_934,
        allocations: 1_994,
        peak_bytes: 107_199,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 1005,
        wire: 8288,
    },
    Budget {
        path: Path::CommitPartyScored,
        conversions: 8,
        least: 1_646,
        allocations: 1_706,
        peak_bytes: 140_901,
        round_trips: 7,
        pings: 4,
        nested: 4,
        notifies: 0,
        wal: 7720,
        wire: 7725,
    },
    Budget {
        path: Path::ReadVersion,
        conversions: 0,
        least: 810,
        allocations: 869,
        peak_bytes: 162_800,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 1206,
        wire: 1140,
    },
    Budget {
        path: Path::CommitUpdate,
        conversions: 5,
        least: 13_912,
        allocations: 13_971,
        peak_bytes: 1_186_417,
        round_trips: 2,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 162_269,
        wire: 85_837,
    },
    Budget {
        path: Path::CommitDelete,
        conversions: 2,
        least: 989,
        allocations: 1_048,
        peak_bytes: 135_002,
        round_trips: 2,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 3622,
        wire: 2979,
    },
    Budget {
        path: Path::DirectoryCreate,
        conversions: 5,
        least: 1_082,
        allocations: 1_141,
        peak_bytes: 150_606,
        round_trips: 2,
        pings: 1,
        nested: 2,
        notifies: 0,
        wal: 4648,
        wire: 3512,
    },
    Budget {
        path: Path::DirectoryUpdate,
        conversions: 4,
        least: 1_035,
        allocations: 1_094,
        peak_bytes: 152_696,
        round_trips: 2,
        pings: 1,
        nested: 2,
        notifies: 0,
        wal: 3678,
        wire: 3326,
    },
    Budget {
        path: Path::DirectoryDelete,
        conversions: 2,
        least: 919,
        allocations: 978,
        peak_bytes: 144_129,
        round_trips: 2,
        pings: 1,
        nested: 2,
        notifies: 0,
        wal: 3590,
        wire: 2861,
    },
    Budget {
        path: Path::PartyUpdate,
        conversions: 8,
        least: 1_510,
        allocations: 1_570,
        peak_bytes: 129_641,
        round_trips: 7,
        pings: 4,
        nested: 4,
        notifies: 0,
        wal: 5145,
        wire: 6402,
    },
    Budget {
        path: Path::PartyDelete,
        conversions: 2,
        least: 1_126,
        allocations: 1_186,
        peak_bytes: 112_950,
        round_trips: 7,
        pings: 3,
        nested: 4,
        notifies: 0,
        wal: 3731,
        wire: 4969,
    },
    Budget {
        path: Path::CommitOrganisation,
        conversions: 8,
        least: 1_173,
        allocations: 1_233,
        peak_bytes: 126_183,
        round_trips: 6,
        pings: 3,
        nested: 2,
        notifies: 0,
        wal: 5341,
        wire: 5030,
    },
    Budget {
        path: Path::CommitGroup,
        conversions: 8,
        least: 1_169,
        allocations: 1_229,
        peak_bytes: 125_084,
        round_trips: 6,
        pings: 3,
        nested: 2,
        notifies: 0,
        wal: 5185,
        wire: 4866,
    },
    Budget {
        path: Path::CommitRole,
        conversions: 9,
        least: 1_619,
        allocations: 1_679,
        peak_bytes: 126_256,
        round_trips: 13,
        pings: 4,
        nested: 5,
        notifies: 0,
        wal: 5358,
        wire: 8224,
    },
    Budget {
        path: Path::CommitAgent,
        conversions: 8,
        least: 1_159,
        allocations: 1_219,
        peak_bytes: 126_026,
        round_trips: 6,
        pings: 3,
        nested: 2,
        notifies: 0,
        wal: 5185,
        wire: 4846,
    },
    Budget {
        path: Path::EhrCreate,
        conversions: 11,
        least: 1_405,
        allocations: 1_465,
        peak_bytes: 126_000,
        round_trips: 2,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 7161,
        wire: 5035,
    },
    Budget {
        path: Path::EhrDelete,
        conversions: 0,
        least: 650,
        allocations: 709,
        peak_bytes: 103_000,
        round_trips: 8,
        pings: 3,
        nested: 23,
        notifies: 0,
        // NOTE: owner-delegated decision of 2026-12-09 (#7367), the WAL counts the deletion register
        // row and its index entry.
        wal: 24_599,
        wire: 1977,
    },
    Budget {
        path: Path::TemplateRead,
        conversions: 0,
        least: 470,
        allocations: 530,
        peak_bytes: 1_998_058,
        round_trips: 2,
        pings: 2,
        nested: 0,
        notifies: 0,
        wal: 1013,
        wire: 888,
    },
    Budget {
        path: Path::TemplateExample,
        conversions: 0,
        least: 1_988,
        allocations: 2_048,
        peak_bytes: 154_000,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 1021,
        wire: 878,
    },
    Budget {
        path: Path::QueryStore,
        conversions: 0,
        least: 1_159,
        allocations: 1_219,
        peak_bytes: 110_000,
        round_trips: 5,
        pings: 2,
        nested: 1,
        notifies: 0,
        wal: 1657,
        wire: 2134,
    },
    Budget {
        path: Path::QueryGet,
        conversions: 1,
        least: 485,
        allocations: 545,
        peak_bytes: 72_000,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 1013,
        wire: 993,
    },
    Budget {
        path: Path::QueryList,
        conversions: 1,
        least: 453,
        allocations: 513,
        peak_bytes: 72_000,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 989,
        wire: 930,
    },
    Budget {
        path: Path::QueryRun,
        conversions: 1,
        least: 1_714,
        allocations: 1_802,
        peak_bytes: 107_000,
        round_trips: 3,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 2708,
        wire: 4864,
    },
    Budget {
        path: Path::CommitStructured,
        conversions: 5,
        least: 31_969,
        allocations: 32_028,
        peak_bytes: 1_255_568,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        // NOTE: #7848, owner decision 2026-12-21: two MAXALIGN steps of headroom
        // until the commit WAL count is deterministic.
        wal: 162_322,
        wire: 85_247,
    },
    Budget {
        path: Path::ReadStructured,
        conversions: 0,
        least: 780,
        allocations: 2_276,
        peak_bytes: 149_878,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 1206,
        wire: 15_387,
    },
    Budget {
        path: Path::ContributionRead,
        conversions: 5,
        least: 987,
        allocations: 1059,
        peak_bytes: 130_617,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 1270,
        wire: 1947,
    },
    Budget {
        path: Path::ReadStatusAtTime,
        conversions: 0,
        least: 716,
        allocations: 775,
        peak_bytes: 122_708,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 1126,
        wire: 2050,
    },
    Budget {
        path: Path::DirectoryRead,
        conversions: 0,
        least: 680,
        allocations: 739,
        peak_bytes: 122_620,
        round_trips: 1,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 1126,
        wire: 2044,
    },
    Budget {
        path: Path::CommitContributionRepresentation,
        conversions: 10,
        least: 14_281,
        allocations: 14_340,
        peak_bytes: 1_309_850,
        round_trips: 2,
        pings: 1,
        nested: 1,
        notifies: 0,
        wal: 162_739,
        wire: 85_686,
    },
    Budget {
        path: Path::CommitPartyContribution,
        conversions: 11,
        least: 1_465,
        allocations: 1_525,
        peak_bytes: 157_956,
        round_trips: 14,
        pings: 5,
        nested: 2,
        notifies: 0,
        wal: 5416,
        wire: 6087,
    },
];

/// The paths in the order [`BUDGETS`] measures them, which keeps the access
/// records and parties a later path writes out of what an earlier one reads.
pub(super) fn order() -> impl Iterator<Item = Path> {
    BUDGETS.iter().map(|budget| budget.path)
}

/// Counts, inside a [`PATH_SPAN`] span, the `sqlx::query` events (the round
/// trips), the `taken` events of [`ferroehr::db::acquire::HOLD`] (the release
/// pings) and the conversion events by their `op`.
///
/// The `sqlx::query` events are enabled only while [`Counter::statements`]
/// holds: sqlx formats a copy of each statement's text for an enabled event
/// (`sqlx_core::logger::QueryLogger::finish`), which a server whose filter
/// leaves them off never makes, so a request's allocations are measured with
/// them off and its round trips counted in a pass of their own (#7611).
#[derive(Clone, Default)]
struct Counter(Arc<Mutex<Counts>>, Arc<std::sync::atomic::AtomicBool>);

impl Counter {
    /// Enables the `sqlx::query` events when `on`, for the pass that counts
    /// round trips.
    fn statements(&self, on: bool) {
        self.1.store(on, std::sync::atomic::Ordering::SeqCst);
    }

    /// Whether the `sqlx::query` events are on, so a window counts its own
    /// round trips: a test that compares two paths in one window each, under
    /// the same events, measures them so.
    fn counting(&self) -> bool {
        self.1.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// What a [`Counter`] saw.
#[derive(Default)]
struct Counts {
    round_trips: u64,
    /// The connections taken from a pool, each given back with a release ping.
    pings: u64,
    conversions: BTreeMap<String, u64>,
    /// The round trips by the opening words of their statement.
    sent: BTreeMap<String, u64>,
    /// The token resolutions among the round trips.
    resolves: u64,
}

/// Reads the `op` field of a conversion event, and the statement of a
/// `sqlx::query` event.
#[derive(Default)]
struct Op(String, String);

impl Visit for Op {
    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "op" => value.clone_into(&mut self.0),
            "db.statement" if !value.is_empty() => self.1 = opening(value),
            "summary" if self.1.is_empty() => self.1 = opening(value),
            _ => {}
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "op" && self.0.is_empty() {
            self.0 = format!("{value:?}");
        }
    }
}

/// Whether a [`ferroehr::db::acquire::HOLD`] event marks a connection taken
/// from its pool, read without allocating on the measured thread.
#[derive(Default)]
struct Taken(bool);

impl Visit for Taken {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            let mut rest = Rest(Some("taken"));
            self.0 = write!(rest, "{value:?}").is_ok() && rest.0 == Some("");
        }
    }
}

/// What is left of an expected text as a message is written into it; `None`
/// once the message departs from it.
struct Rest<'a>(Option<&'a str>);

impl std::fmt::Write for Rest<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0 = self.0.and_then(|rest| rest.strip_prefix(s));
        self.0.map(|_| ()).ok_or(std::fmt::Error)
    }
}

/// Whether the report lists each path's round trips by statement: set it to
/// see them, and leave it off for the budget, since reading them allocates on
/// the measured thread.
const LIST_SENT: bool = false;

/// The opening words of `statement`, its whitespace collapsed.
fn opening(statement: &str) -> String {
    statement
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(100)
        .collect()
}

impl<S> tracing_subscriber::Layer<S> for Counter
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
{
    // NOTE: our own design (#6321), the stage spans are left disabled, so this
    // budget counts what the request allocates with no stage marked.
    fn enabled(&self, metadata: &tracing::Metadata<'_>, _: Context<'_, S>) -> bool {
        let target = metadata.target();
        target != ferroehr::telemetry::stage::TARGET
            && (target != "sqlx::query" || self.1.load(std::sync::atomic::Ordering::SeqCst))
    }

    // NOTE: our own design (#7611), the `sqlx::query` events are asked about each time, as a
    // pass turns them on and off.
    fn register_callsite(
        &self,
        metadata: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        if metadata.target() == "sqlx::query" {
            tracing::subscriber::Interest::sometimes()
        } else if metadata.target() == ferroehr::telemetry::stage::TARGET {
            tracing::subscriber::Interest::never()
        } else {
            tracing::subscriber::Interest::always()
        }
    }

    fn on_event(&self, event: &tracing::Event<'_>, ctx: Context<'_, S>) {
        let target = event.metadata().target();
        let conversion = target == openehr_its::conversion::TARGET;
        let hold = target == ferroehr::db::acquire::HOLD;
        if !conversion && !hold && target != "sqlx::query" {
            return;
        }
        let Some(scope) = ctx.event_scope(event) else {
            return;
        };
        let names: Vec<&str> = scope.map(|span| span.name()).collect();
        if !names.contains(&PATH_SPAN) {
            return;
        }
        let mut counts = self.0.lock().unwrap();
        if hold {
            let mut taken = Taken::default();
            event.record(&mut taken);
            if taken.0 {
                counts.pings += 1;
            }
        } else if conversion {
            let mut op = Op::default();
            event.record(&mut op);
            *counts.conversions.entry(op.0).or_default() += 1;
        } else if !names.contains(&ferroehr::db::pool::SESSION_SETUP_SPAN) {
            counts.round_trips += 1;
            if super::resolves(event) {
                counts.resolves += 1;
            }
            // The statements are read only on request: reading them allocates on
            // the measured thread.
            if LIST_SENT {
                let mut op = Op::default();
                event.record(&mut op);
                *counts.sent.entry(opening(&op.1)).or_default() += 1;
            }
        }
    }
}

/// The allocations made while a future was polled on whichever thread
/// polled it, and the most it held at once.
#[derive(Default)]
struct Allocated {
    count: u64,
    bytes: u64,
    held: i64,
    peak: i64,
    /// Each poll: its allocations, its bytes and whether it was ready.
    polls: Vec<(u64, u64, bool)>,
}

/// A future whose every poll is measured into an [`Allocated`].
struct Measured<'a, F> {
    inner: Pin<Box<F>>,
    into: &'a mut Allocated,
}

impl<F: Future> Future for Measured<'_, F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut task::Context<'_>) -> Poll<F::Output> {
        let this = &mut *self;
        let mut out = Poll::Pending;
        let info = allocation_counter::measure(|| out = this.inner.as_mut().poll(cx));
        this.into.count += info.count_total;
        this.into.bytes += info.bytes_total;
        this.into.peak = this
            .into
            .peak
            .max(this.into.held + i64::try_from(info.bytes_max).unwrap());
        this.into.held += info.bytes_current;
        this.into
            .polls
            .push((info.count_total, info.bytes_total, out.is_ready()));
        out
    }
}

/// One request, owned so it can be built again for each send.
pub(super) struct Call {
    method: &'static str,
    uri: String,
    user: &'static str,
    accept: &'static str,
    headers: Vec<(&'static str, String)>,
    body: Option<(&'static str, String)>,
}

impl Call {
    pub(super) fn request(&self) -> Request<Body> {
        let mut builder = Request::builder()
            .method(self.method)
            .uri(&self.uri)
            .header(header::AUTHORIZATION, credential(self.user))
            .header(header::ACCEPT, self.accept);
        for (name, value) in &self.headers {
            builder = builder.header(*name, value);
        }
        match &self.body {
            Some((content_type, body)) => builder
                .header(header::CONTENT_TYPE, *content_type)
                .body(Body::from(body.clone())),
            None => builder.body(Body::empty()),
        }
        .unwrap()
    }
}

/// Sends `request` and reads its whole answer.
pub(super) async fn exchange(
    app: &Router,
    request: Request<Body>,
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let response = app.clone().oneshot(request).await.expect("a response");
    let status = response.status();
    let headers = response.headers().clone();
    let body = response
        .into_body()
        .collect()
        .await
        .expect("the body")
        .to_bytes();
    (status, headers, body.to_vec())
}

/// Sends `call` unmeasured; its status, headers and body.
async fn plain(app: &Router, call: &Call) -> (StatusCode, HeaderMap, String) {
    let (status, headers, body) = exchange(app, call.request()).await;
    (status, headers, String::from_utf8(body).unwrap())
}

/// The fixtures the paths read and write.
pub(super) struct World {
    ehrs: Vec<(String, String)>,
    xml: String,
    flat: String,
    structured: String,
    template_id: String,
    party: String,
    person: String,
    /// The PERSON with two ordinals and two scales in its details.
    scored: String,
    /// An instant after every fixture commit, at microsecond width.
    at: String,
    /// The instant the records [`Path::Iti81`] pages through end at, set
    /// right before its requests ([`Self::page`]).
    page_at: Mutex<String>,
    /// The `EHR_STATUS` a status commit writes, without its `uid`.
    status: String,
    /// The current `EHR_STATUS` version uid of each EHR, which the next status
    /// commit names in `If-Match`.
    status_uids: Mutex<Vec<String>>,
    /// The EHRs whose settings make a read depend on the object, so it is
    /// judged on its own row and served from the version copy, each with the
    /// version uid of its composition; built right before their path.
    judged: Mutex<Vec<(String, String)>>,
    /// The current version uid of each EHR's composition, which the next
    /// update names in `If-Match`.
    update_uids: Mutex<Vec<String>>,
    /// The compositions the deletes remove, each with its EHR and the version
    /// uid the delete names; built right before their path.
    deletable: Mutex<Vec<(String, String)>>,
    /// The EHRs the directory paths write, one per request, each with the
    /// object id of its composition, which its FOLDER references, and its
    /// directory's current version uid; built right before their paths.
    directories: Mutex<Vec<(String, String, String)>>,
    /// The PERSONs the party updates and deletes write, one per request, each
    /// with its current version uid; built right before their paths.
    parties: Mutex<Vec<String>>,
    /// The EHRs the administrative deletes remove, one per request, each
    /// with a composition; built right before their path.
    doomed: Mutex<Vec<String>>,
    /// One CONTRIBUTION of each EHR with its uid, which
    /// [`Path::ContributionRead`] reads; built right before its path.
    contributions: Mutex<Vec<(String, String)>>,
}

/// The stored query the stored-query paths store, read, list and run.
const STORED: &str = "org.ferroehr.budget::compositions";

/// The `ETag` value of a response, unquoted.
fn etag(headers: &HeaderMap) -> String {
    headers
        .get(header::ETAG)
        .and_then(|v| v.to_str().ok())
        .expect("an ETag")
        .trim_start_matches("W/")
        .trim_matches('"')
        .to_owned()
}

/// The versioned-object id an `ETag` names.
fn object_id(headers: &HeaderMap) -> String {
    headers
        .get(header::ETAG)
        .and_then(|v| v.to_str().ok())
        .expect("an ETag")
        .trim_start_matches("W/")
        .trim_matches('"')
        .split("::")
        .next()
        .expect("an object id")
        .to_owned()
}

impl World {
    pub(super) async fn build(app: &Router) -> Self {
        let mut ehrs = Vec::new();
        for _ in 0..EHRS {
            ehrs.push(ehr_with_composition(app).await);
        }
        let (ehr, vo) = &ehrs[0];
        let read = |accept| Call {
            method: "GET",
            uri: format!("{BASE}/ehr/{ehr}/composition/{vo}"),
            user: "root",
            accept,
            headers: Vec::new(),
            body: None,
        };
        let (status, _, xml) = plain(app, &read(XML)).await;
        assert_eq!(status, StatusCode::OK, "the XML read: {xml}");
        let (status, _, flat) = plain(app, &read(FLAT)).await;
        assert_eq!(status, StatusCode::OK, "the FLAT read: {flat}");
        let (status, _, structured) = plain(app, &read(STRUCTURED)).await;
        assert_eq!(status, StatusCode::OK, "the STRUCTURED read: {structured}");
        let template_id =
            common::ips_canonical_composition()["archetype_details"]["template_id"]["value"]
                .as_str()
                .expect("the IPS template id")
                .to_owned();
        let person = demographic_fixture("person");
        let (status, headers, body) = plain(
            app,
            &Call {
                method: "POST",
                uri: format!("{BASE}/demographic/person"),
                user: "root",
                accept: JSON,
                headers: Vec::new(),
                body: Some((JSON, person.clone())),
            },
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "the person: {body}");
        let mut status_uids = Vec::new();
        let mut status_body = String::new();
        for (ehr, _) in &ehrs {
            let (code, headers, body) = plain(
                app,
                &Call {
                    method: "GET",
                    uri: format!("{BASE}/ehr/{ehr}/ehr_status"),
                    user: "root",
                    accept: JSON,
                    headers: Vec::new(),
                    body: None,
                },
            )
            .await;
            assert_eq!(code, StatusCode::OK, "the EHR_STATUS: {body}");
            status_uids.push(etag(&headers));
            let mut value: Value = serde_json::from_str(&body).expect("the EHR_STATUS");
            value
                .as_object_mut()
                .expect("an object")
                .shift_remove("uid");
            status_body = value.to_string();
        }
        Self {
            xml,
            flat,
            structured,
            template_id,
            party: object_id(&headers),
            scored: scored(&person),
            person,
            at: ferroehr::system_log::content_digest::instant(jiff::Timestamp::now()),
            update_uids: Mutex::new(
                ehrs.iter()
                    .map(|(_, vo)| format!("{vo}::{}::1", system_id(&status_uids)))
                    .collect(),
            ),
            ehrs,
            status: status_body,
            status_uids: Mutex::new(status_uids),
            judged: Mutex::new(Vec::new()),
            page_at: Mutex::new(String::new()),
            deletable: Mutex::new(Vec::new()),
            directories: Mutex::new(Vec::new()),
            parties: Mutex::new(Vec::new()),
            doomed: Mutex::new(Vec::new()),
            contributions: Mutex::new(Vec::new()),
        }
    }

    /// Commits the PERSONs [`Path::PartyUpdate`] updates and
    /// [`Path::PartyDelete`] then deletes, one per request.
    async fn parties(&self, app: &Router) {
        let mut parties = Vec::new();
        for _ in 0..FIXTURES {
            let (status, headers, body) =
                plain(app, &Self::party_commit(self.person.clone())).await;
            assert_eq!(status, StatusCode::CREATED, "a person to update: {body}");
            parties.push(etag(&headers));
        }
        *self.parties.lock().unwrap() = parties;
    }

    /// The `n`th party update or delete, of the `n`th PERSON
    /// [`Self::parties`] committed, an update naming its `n` in the name so
    /// each one stores new content.
    fn party_write(&self, path: Path, n: usize) -> Call {
        let tip = self.parties.lock().unwrap()[n].clone();
        if path == Path::PartyDelete {
            return Call {
                method: "DELETE",
                uri: format!("{BASE}/demographic/person/{tip}"),
                user: "root",
                accept: JSON,
                headers: Vec::new(),
                body: None,
            };
        }
        let vo = tip.split("::").next().expect("an object id");
        let mut body: Value = serde_json::from_str(&self.person).expect("the person fixture");
        body["name"]["value"] = Value::from(format!("person {n}"));
        Call {
            method: "PUT",
            uri: format!("{BASE}/demographic/person/{vo}"),
            user: "root",
            accept: JSON,
            headers: vec![
                ("Prefer", "return=minimal".to_owned()),
                ("If-Match", format!("\"{tip}\"")),
            ],
            body: Some((JSON, body.to_string())),
        }
    }

    /// The commit of `path`'s party kind from its fixture: an ORGANISATION,
    /// GROUP or AGENT as the corpus holds it, a ROLE performed by the world's
    /// PERSON.
    fn kind_commit(&self, path: Path) -> Call {
        let kind = match path {
            Path::CommitOrganisation => "organisation",
            Path::CommitGroup => "group",
            Path::CommitRole => "role",
            _ => "agent",
        };
        let mut body: Value = serde_json::from_str(&demographic_fixture(kind)).expect("a fixture");
        if kind == "role" {
            body["performer"]["id"]["value"] = Value::from(self.party.clone());
        }
        Call {
            method: "POST",
            uri: format!("{BASE}/demographic/{kind}"),
            user: "root",
            accept: JSON,
            headers: vec![("Prefer", "return=minimal".to_owned())],
            body: Some((JSON, body.to_string())),
        }
    }

    /// Builds what `path` reads or writes besides the shared fixtures, right
    /// before its requests.
    pub(super) async fn prepare(
        &self,
        app: &Router,
        svc: &ferroehr::service::FerroEhrService,
        path: Path,
    ) {
        match path {
            Path::Iti81 => self.page(app).await,
            Path::ReadVersion => self.judge_on_objects(app, svc).await,
            Path::CommitDelete => self.deletable(app).await,
            Path::DirectoryCreate => self.directories(app).await,
            Path::PartyUpdate => self.parties(app).await,
            Path::EhrDelete => self.doomed(app).await,
            Path::ContributionRead => self.contributions(app).await,
            Path::DirectoryRead => self.held_directories(app).await,
            Path::QueryStore => {
                let (status, _, body) = plain(app, &self.call(Path::QueryStore, 0)).await;
                assert!(status.is_success(), "the stored query: {body}");
            }
            _ => {}
        }
    }

    /// Sends the [`WARM`] requests of `path` that go before its measured ones.
    pub(super) async fn warm(&self, app: &Router, path: Path) {
        for n in 0..WARM {
            let n = usize::try_from(n).unwrap();
            let (status, headers, body) = plain(app, &self.call(path, n)).await;
            assert!(status.is_success(), "{}: {status} {body}", path.name());
            self.observe(path, n, &headers);
        }
    }

    /// Writes the records of [`PAGE_OWN`] pages, and ends the records
    /// [`Path::Iti81`] serves there: its own ten and the population query's
    /// ten newest, the same twenty on every request.
    async fn page(&self, app: &Router) {
        for _ in 0..PAGE_OWN {
            let (status, _, body) = plain(app, &Self::iti81(None)).await;
            assert_eq!(status, StatusCode::OK, "a page: {body}");
        }
        *self.page_at.lock().unwrap() =
            ferroehr::system_log::content_digest::instant(jiff::Timestamp::now());
    }

    /// An ITI-81 page of the records up to `upto`, or of every record.
    fn iti81(upto: Option<&str>) -> Call {
        let upto = upto.map_or_else(String::new, |at| format!("&date=le{at}"));
        Call {
            method: "GET",
            uri: format!("{FHIR}/AuditEvent?date=ge2026-01-01{upto}&_count=20"),
            user: "root",
            accept: "application/fhir+json",
            headers: Vec::new(),
            body: None,
        }
    }

    /// Builds the EHRs of the directory paths, one per request, each with a
    /// composition its FOLDER references.
    async fn directories(&self, app: &Router) {
        let mut directories = Vec::new();
        for _ in 0..FIXTURES {
            let (ehr, vo) = ehr_with_composition(app).await;
            directories.push((ehr, vo, String::new()));
        }
        *self.directories.lock().unwrap() = directories;
    }

    /// The `n`th request of a directory path: a create, an update or a delete
    /// of the directory of the `n`th EHR [`Self::directories`] built.
    fn directory(&self, path: Path, n: usize) -> Call {
        let (ehr, vo, tip) = self.directories.lock().unwrap()[n].clone();
        let folder = folder(n, &vo);
        let mut headers = vec![("Prefer", "return=minimal".to_owned())];
        if path != Path::DirectoryCreate {
            headers.push(("If-Match", format!("\"{tip}\"")));
        }
        let (method, body) = match path {
            Path::DirectoryCreate => ("POST", Some((JSON, folder.to_string()))),
            Path::DirectoryUpdate => ("PUT", Some((JSON, folder.to_string()))),
            _ => ("DELETE", None),
        };
        Call {
            method,
            uri: format!("{BASE}/ehr/{ehr}/directory"),
            user: "root",
            accept: JSON,
            headers,
            body,
        }
    }

    /// Gives each EHR of the shared fixtures a directory, which
    /// [`Path::DirectoryRead`] reads.
    async fn held_directories(&self, app: &Router) {
        for (n, (ehr, vo)) in self.ehrs.iter().enumerate() {
            let (status, _, body) = plain(
                app,
                &Call {
                    method: "POST",
                    uri: format!("{BASE}/ehr/{ehr}/directory"),
                    user: "root",
                    accept: JSON,
                    headers: Vec::new(),
                    body: Some((JSON, folder(n, vo).to_string())),
                },
            )
            .await;
            assert_eq!(status, StatusCode::CREATED, "a directory: {body}");
        }
    }

    /// Commits one CONTRIBUTION to each EHR of the shared fixtures, which
    /// [`Path::ContributionRead`] reads.
    async fn contributions(&self, app: &Router) {
        let mut contributions = Vec::new();
        for (ehr, _) in &self.ehrs {
            let (status, headers, body) = plain(
                app,
                &Call {
                    method: "POST",
                    uri: format!("{BASE}/ehr/{ehr}/contribution"),
                    user: "root",
                    accept: JSON,
                    headers: Vec::new(),
                    body: Some((
                        JSON,
                        contribution(&common::ips_canonical_composition()).to_string(),
                    )),
                },
            )
            .await;
            assert_eq!(status, StatusCode::CREATED, "a contribution: {body}");
            contributions.push((ehr.clone(), etag(&headers)));
        }
        *self.contributions.lock().unwrap() = contributions;
    }

    /// Builds the EHRs of [`Path::ReadVersion`]: each restricts an object it
    /// does not hold, so its settings name an object and a read of its
    /// composition by version id is judged on the object's own row (#5959)
    /// and read from the version copy (#5778), which one read of each fills.
    async fn judge_on_objects(&self, app: &Router, svc: &ferroehr::service::FerroEhrService) {
        let mut judged = Vec::new();
        for _ in 0..EHRS {
            let (ehr, vo) = ehr_with_composition(app).await;
            let elsewhere = uuid::Uuid::now_v7().to_string();
            let restriction = common::access_directive("restriction", &[elsewhere.as_str()]);
            common::commit_access_settings(
                svc,
                ehr.parse().expect("an EHR id"),
                common::directive_settings(&[restriction]),
            )
            .await;
            let version = format!("{vo}::{}::1", self.system_id());
            judged.push((ehr, version));
        }
        *self.judged.lock().unwrap() = judged;
        for n in 0..EHRS {
            let (status, _, body) = plain(app, &self.read_version(n)).await;
            assert_eq!(status, StatusCode::OK, "a read that fills the copy: {body}");
        }
    }

    /// The system id the server stamps into the version uids it writes.
    fn system_id(&self) -> String {
        system_id(&self.status_uids.lock().unwrap())
    }

    /// Commits the compositions [`Path::CommitDelete`] removes, one per
    /// request, spread over the EHRs.
    async fn deletable(&self, app: &Router) {
        let mut deletable = Vec::new();
        for n in 0..usize::try_from(FIXTURES).unwrap() {
            let (ehr, _) = &self.ehrs[n % self.ehrs.len()];
            let (status, headers, body) = plain(
                app,
                &Call {
                    method: "POST",
                    uri: format!("{BASE}/ehr/{ehr}/composition"),
                    user: "root",
                    accept: JSON,
                    headers: vec![("Prefer", "return=minimal".to_owned())],
                    body: Some((JSON, common::ips_canonical_composition().to_string())),
                },
            )
            .await;
            assert_eq!(
                status,
                StatusCode::CREATED,
                "a composition to delete: {body}"
            );
            deletable.push((ehr.clone(), etag(&headers)));
        }
        *self.deletable.lock().unwrap() = deletable;
    }

    /// Records what the answer to the `n`th request of `path` changed.
    pub(super) fn observe(&self, path: Path, n: usize, headers: &HeaderMap) {
        match path {
            Path::CommitStatus => {
                self.status_uids.lock().unwrap()[n % self.ehrs.len()] = etag(headers);
            }
            Path::CommitUpdate => {
                self.update_uids.lock().unwrap()[n % self.ehrs.len()] = etag(headers);
            }
            Path::DirectoryCreate | Path::DirectoryUpdate => {
                self.directories.lock().unwrap()[n].2 = etag(headers);
            }
            Path::PartyUpdate => {
                self.parties.lock().unwrap()[n] = etag(headers);
            }
            _ => {}
        }
    }

    /// The `n`th delete, of a composition [`Self::deletable`] committed.
    fn delete(&self, n: usize) -> Call {
        let (ehr, version) = self.deletable.lock().unwrap()[n].clone();
        Call {
            method: "DELETE",
            uri: format!("{BASE}/ehr/{ehr}/composition/{version}"),
            user: "root",
            accept: JSON,
            headers: Vec::new(),
            body: None,
        }
    }

    /// The `n`th update, of the composition of the EHR `ehr`, with a start
    /// time of its own so each one stores new content.
    fn update(&self, ehr: &str, n: usize) -> Call {
        let tip = self.update_uids.lock().unwrap()[n % self.ehrs.len()].clone();
        let vo = tip.split("::").next().expect("an object id");
        let mut body = common::ips_canonical_composition();
        body.as_object_mut().expect("an object").shift_remove("uid");
        body["context"]["start_time"]["value"] =
            Value::from(format!("2021-12-03T17:34:{:02}.849379+01:00", n % 60));
        Call {
            method: "PUT",
            uri: format!("{BASE}/ehr/{ehr}/composition/{vo}"),
            user: "root",
            accept: JSON,
            headers: vec![
                ("Prefer", "return=minimal".to_owned()),
                ("If-Match", format!("\"{tip}\"")),
            ],
            body: Some((JSON, body.to_string())),
        }
    }

    /// The `n`th status commit, to the EHR `ehr`.
    fn status_commit(&self, ehr: &str, n: usize) -> Call {
        let tip = self.status_uids.lock().unwrap()[n % self.ehrs.len()].clone();
        Call {
            method: "PUT",
            uri: format!("{BASE}/ehr/{ehr}/ehr_status"),
            user: "root",
            accept: JSON,
            headers: vec![
                ("Prefer", "return=minimal".to_owned()),
                ("If-Match", format!("\"{tip}\"")),
            ],
            body: Some((JSON, self.status.clone())),
        }
    }

    /// The `n`th request of `path`.
    pub(super) fn call(&self, path: Path, n: usize) -> Call {
        let (ehr, vo) = &self.ehrs[n % self.ehrs.len()];
        let minimal = vec![("Prefer", "return=minimal".to_owned())];
        let commit = |content_type, body: String, mut headers: Vec<(&'static str, String)>| {
            headers.extend(minimal.clone());
            Call {
                method: "POST",
                uri: format!("{BASE}/ehr/{ehr}/composition"),
                user: "root",
                accept: JSON,
                headers,
                body: Some((content_type, body)),
            }
        };
        let get = |uri: String, user, accept| Call {
            method: "GET",
            uri,
            user,
            accept,
            headers: Vec::new(),
            body: None,
        };
        let composition = format!("{BASE}/ehr/{ehr}/composition/{vo}");
        let aql = |body: Value| Call {
            method: "POST",
            uri: format!("{BASE}/query/aql"),
            user: "nurse",
            accept: JSON,
            headers: Vec::new(),
            body: Some((JSON, body.to_string())),
        };
        match path {
            Path::CommitJson => commit(
                JSON,
                common::ips_canonical_composition().to_string(),
                Vec::new(),
            ),
            Path::CommitXml => commit(XML, self.xml.clone(), Vec::new()),
            Path::CommitTwin => commit(JSON, episode_ips("openehr_accesx").to_string(), Vec::new()),
            Path::CommitPlaced => {
                commit(JSON, episode_ips("openehr_access").to_string(), Vec::new())
            }
            Path::CommitFlat => commit(
                FLAT,
                self.flat.clone(),
                vec![("openehr-template-id", self.template_id.clone())],
            ),
            Path::ReadJson => get(composition, "nurse", JSON),
            Path::ReadXml => get(composition, "nurse", XML),
            Path::ReadFlat => get(composition, "nurse", FLAT),
            Path::EhrRead => get(format!("{BASE}/ehr/{ehr}"), "nurse", JSON),
            Path::AqlSingle => aql(serde_json::json!({
                "q": "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c WHERE e/ehr_id/value = $ehr",
                "query_parameters": { "ehr": ehr },
            })),
            Path::AqlPopulation => {
                aql(serde_json::json!({ "q": "SELECT e/ehr_id/value FROM EHR e LIMIT 20" }))
            }
            Path::AqlMatches => aql(serde_json::json!({
                "q": "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
                      CONTAINS ELEMENT el[at0020] WHERE el/value/value \
                      matches {'Medication item 83', $item}",
                "query_parameters": { "item": "Medication item 84" },
            })),
            Path::AqlParty => aql(serde_json::json!({
                "q": "SELECT p/uid/value, p/name/value FROM PERSON p LIMIT 20",
            })),
            Path::Iti81 => Self::iti81(Some(&self.page_at.lock().unwrap())),
            Path::PartyRead => get(
                format!("{BASE}/demographic/person/{}", self.party),
                "root",
                JSON,
            ),
            Path::ReadAtTime => get(
                format!("{composition}?version_at_time={}", self.at),
                "nurse",
                JSON,
            ),
            Path::CommitStatus => self.status_commit(ehr, n),
            Path::ReadStatus => get(format!("{BASE}/ehr/{ehr}/ehr_status"), "nurse", JSON),
            Path::CommitUpdate => self.update(ehr, n),
            Path::CommitDelete => self.delete(n),
            Path::DirectoryCreate | Path::DirectoryUpdate | Path::DirectoryDelete => {
                self.directory(path, n)
            }
            Path::ReadVersion => self.read_version(n),
            Path::CommitStructured
            | Path::CommitContribution
            | Path::CommitContributionRepresentation
            | Path::ReadStructured
            | Path::ContributionRead
            | Path::ReadStatusAtTime
            | Path::DirectoryRead => self.rest_of_mix(path, ehr, vo, n),
            _ => self.party_call(path, ehr, n),
        }
    }

    /// The `n`th request of a path of the mix beyond the compositions: an EHR
    /// create or administrative delete, a template read, or a stored query.
    fn mix_call(&self, path: Path, ehr: &str, n: usize) -> Call {
        let get = |uri: String, accept| Call {
            method: "GET",
            uri,
            user: "root",
            accept,
            headers: Vec::new(),
            body: None,
        };
        let template = format!(
            "{BASE}/definition/template/adl1.4/{}",
            urlencoding::encode(&self.template_id)
        );
        match path {
            Path::EhrCreate => Call {
                method: "POST",
                uri: format!("{BASE}/ehr"),
                user: "root",
                accept: JSON,
                headers: vec![("Prefer", "return=minimal".to_owned())],
                body: None,
            },
            Path::EhrDelete => Call {
                method: "DELETE",
                uri: format!("{BASE}/admin/ehr/{}", self.doomed.lock().unwrap()[n]),
                user: "root",
                accept: JSON,
                headers: Vec::new(),
                body: None,
            },
            Path::TemplateRead => get(template, XML),
            Path::TemplateExample => get(format!("{template}/example"), JSON),
            Path::QueryStore => Call {
                method: "PUT",
                uri: format!("{BASE}/definition/query/{STORED}"),
                user: "root",
                accept: JSON,
                headers: Vec::new(),
                body: Some((
                    "text/plain",
                    "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c".to_owned(),
                )),
            },
            Path::QueryGet => get(format!("{BASE}/definition/query/{STORED}"), JSON),
            Path::QueryList => get(format!("{BASE}/definition/query"), JSON),
            _ => get(format!("{BASE}/query/{STORED}?ehr_id={ehr}"), JSON),
        }
    }

    /// The `n`th request of a path of the mix the first paths left out: the
    /// STRUCTURED commit and read, the CONTRIBUTION commits and read, the
    /// `EHR_STATUS` read at an instant and the directory read, on the EHR
    /// `ehr` whose composition is `vo`.
    fn rest_of_mix(&self, path: Path, ehr: &str, vo: &str, n: usize) -> Call {
        let get = |uri: String, accept| Call {
            method: "GET",
            uri,
            user: "nurse",
            accept,
            headers: Vec::new(),
            body: None,
        };
        match path {
            Path::CommitStructured => Call {
                method: "POST",
                uri: format!("{BASE}/ehr/{ehr}/composition"),
                user: "root",
                accept: JSON,
                headers: vec![
                    ("openehr-template-id", self.template_id.clone()),
                    ("Prefer", "return=minimal".to_owned()),
                ],
                body: Some((STRUCTURED, self.structured.clone())),
            },
            Path::CommitContribution | Path::CommitContributionRepresentation => Call {
                method: "POST",
                uri: format!("{BASE}/ehr/{ehr}/contribution"),
                user: "root",
                accept: JSON,
                headers: vec![(
                    "Prefer",
                    if path == Path::CommitContribution {
                        "return=minimal"
                    } else {
                        "return=representation"
                    }
                    .to_owned(),
                )],
                body: Some((
                    JSON,
                    contribution(&common::ips_canonical_composition()).to_string(),
                )),
            },
            Path::ReadStructured => get(format!("{BASE}/ehr/{ehr}/composition/{vo}"), STRUCTURED),
            Path::ContributionRead => {
                let (ehr, uid) = self.contributions.lock().unwrap()[n % EHRS].clone();
                get(format!("{BASE}/ehr/{ehr}/contribution/{uid}"), JSON)
            }
            Path::ReadStatusAtTime => get(
                format!("{BASE}/ehr/{ehr}/ehr_status?version_at_time={}", self.at),
                JSON,
            ),
            _ => get(format!("{BASE}/ehr/{ehr}/directory"), JSON),
        }
    }

    /// Builds the EHRs [`Path::EhrDelete`] removes, one per request, each
    /// with a composition.
    async fn doomed(&self, app: &Router) {
        let mut doomed = Vec::new();
        for _ in 0..FIXTURES {
            doomed.push(ehr_with_composition(app).await.0);
        }
        *self.doomed.lock().unwrap() = doomed;
    }

    /// The `n`th request of a party path, or of a path of the mix
    /// [`Self::mix_call`] builds.
    fn party_call(&self, path: Path, ehr: &str, n: usize) -> Call {
        match path {
            Path::EhrCreate
            | Path::EhrDelete
            | Path::TemplateRead
            | Path::TemplateExample
            | Path::QueryStore
            | Path::QueryGet
            | Path::QueryList
            | Path::QueryRun => self.mix_call(path, ehr, n),
            Path::CommitParty => Self::party_commit(self.person.clone()),
            Path::CommitPartyScored => Self::party_commit(self.scored.clone()),
            Path::CommitPartyContribution => Call {
                method: "POST",
                uri: format!("{BASE}/demographic/contribution"),
                user: "root",
                accept: JSON,
                headers: vec![("Prefer", "return=representation".to_owned())],
                body: Some((
                    JSON,
                    contribution(&serde_json::from_str(&self.person).expect("the PERSON"))
                        .to_string(),
                )),
            },
            Path::PartyUpdate | Path::PartyDelete => self.party_write(path, n),
            _ => self.kind_commit(path),
        }
    }

    /// The `n`th read by version id, of a composition of the EHRs
    /// [`Self::judge_on_objects`] built.
    fn read_version(&self, n: usize) -> Call {
        let (ehr, version) = self.judged.lock().unwrap()[n % EHRS].clone();
        Call {
            method: "GET",
            uri: format!("{BASE}/ehr/{ehr}/composition/{version}"),
            user: "nurse",
            accept: JSON,
            headers: Vec::new(),
            body: None,
        }
    }

    /// A commit of the `PERSON` `body`.
    fn party_commit(body: String) -> Call {
        Call {
            method: "POST",
            uri: format!("{BASE}/demographic/person"),
            user: "root",
            accept: JSON,
            headers: vec![("Prefer", "return=minimal".to_owned())],
            body: Some((JSON, body)),
        }
    }
}

/// The `v1` demographic fixture of the party `kind` in the corpus.
fn demographic_fixture(kind: &str) -> String {
    std::fs::read_to_string(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../corpus/fixtures/demographic/{kind}.v1.json")),
    )
    .expect("the demographic fixture")
}

/// The FOLDER of the `n`th directory, referencing the composition `vo`.
fn folder(n: usize, vo: &str) -> Value {
    serde_json::json!({
        "_type": "FOLDER",
        "name": { "_type": "DV_TEXT", "value": format!("directory {n}") },
        "archetype_node_id": "openEHR-EHR-FOLDER.directory.v1",
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                "value": "openEHR-EHR-FOLDER.directory.v1" },
            "rm_version": "1.1.0" },
        "items": [{ "_type": "OBJECT_REF", "namespace": "local", "type": "COMPOSITION",
            "id": { "_type": "HIER_OBJECT_ID", "value": vo } }],
    })
}

/// The system id in the version uids `uids`.
fn system_id(uids: &[String]) -> String {
    uids[0].split("::").nth(1).expect("a system id").to_owned()
}

/// `person` with details holding two `DV_ORDINAL` and two `DV_SCALE`
/// values, whose numbers `idx_node_hot_value_number` indexes (#6090).
fn scored(person: &str) -> String {
    let mut body: Value = serde_json::from_str(person).expect("the person fixture");
    let symbol = |code: &str| {
        serde_json::json!({ "_type": "DV_CODED_TEXT", "value": code,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                "code_string": code } })
    };
    let element = |at: &str, value: Value| {
        serde_json::json!({ "_type": "ELEMENT", "archetype_node_id": at,
            "name": { "_type": "DV_TEXT", "value": at }, "value": value })
    };
    body["details"] = serde_json::json!({
        "_type": "ITEM_TREE",
        "archetype_node_id": "at0100",
        "name": { "_type": "DV_TEXT", "value": "details" },
        "items": [
            element("at0101", serde_json::json!({ "_type": "DV_ORDINAL", "value": 1, "symbol": symbol("at0111") })),
            element("at0102", serde_json::json!({ "_type": "DV_ORDINAL", "value": 3, "symbol": symbol("at0113") })),
            element("at0103", serde_json::json!({ "_type": "DV_SCALE", "value": 2.5, "symbol": symbol("at0122") })),
            element("at0104", serde_json::json!({ "_type": "DV_SCALE", "value": 4.5, "symbol": symbol("at0124") })),
        ],
    });
    body.to_string()
}

/// A CONTRIBUTION that creates `data`.
fn contribution(data: &Value) -> Value {
    let coded = |code: &str, value: &str| {
        serde_json::json!({ "_type": "DV_CODED_TEXT", "value": value,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": code } })
    };
    let committer = serde_json::json!({ "_type": "PARTY_IDENTIFIED",
        "identifiers": [{ "_type": "DV_IDENTIFIER", "issuer": ferroehr::service::DEFAULT_SYSTEM_ID, "id": "root" }] });
    serde_json::json!({
        "_type": "CONTRIBUTION",
        "versions": [ {
            "_type": "ORIGINAL_VERSION",
            "commit_audit": { "change_type": coded("249", "creation"), "committer": committer },
            "lifecycle_state": coded("532", "complete"),
            "data": data,
        } ],
        "audit": { "change_type": coded("249", "creation"), "committer": committer },
    })
}

/// The IPS composition with an `ELEMENT` named `episode` of `terminology`,
/// valued `H|C-17`, in a CLUSTER of the template's `other_context` slot.
fn episode_ips(terminology: &str) -> Value {
    let archetype = "openEHR-EHR-CLUSTER.case_identification.v0";
    let mut body = common::ips_canonical_composition();
    body["context"]["other_context"] = serde_json::json!({ "_type": "ITEM_TREE",
        "archetype_node_id": "at0001", "name": { "_type": "DV_TEXT", "value": "Tree" },
        "items": [{ "_type": "CLUSTER", "archetype_node_id": archetype,
            "archetype_details": { "_type": "ARCHETYPED",
                "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
                "rm_version": "1.0.4" },
            "name": { "_type": "DV_TEXT", "value": "Case identification" },
            "items": [{ "_type": "ELEMENT", "archetype_node_id": "at0001",
                "name": { "_type": "DV_CODED_TEXT", "value": "episode",
                    "defining_code": { "_type": "CODE_PHRASE",
                        "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
                        "code_string": "episode" } },
                "value": { "_type": "DV_IDENTIFIER", "issuer": "H", "id": "C-17" } }] }] });
    body
}

/// What one path measured over its window of [`Path::requests`].
#[derive(Default)]
struct Measure {
    /// The requests of the window.
    requests: u64,
    conversions: BTreeMap<String, u64>,
    /// The allocations, the bytes allocated and the peak of each request.
    each: Vec<Allocated>,
    round_trips: u64,
    pings: u64,
    nested: u64,
    notifies: u64,
    /// The row records of the lower-quartile request.
    wal: u64,
    /// The row records of each request and of the window by relation, with
    /// the chain heads' the figure leaves out.
    wal_ledger: String,
    /// The statements `PostgreSQL` ran nested, and the background rounds the
    /// count leaves out.
    statements: String,
    /// The bytes each request moved over the database wire.
    wire_each: Vec<u64>,
    /// The bytes the window moved over the database wire, by statement.
    wire: super::wire::Ledger,
    /// The statements `PostgreSQL` ran over the window and the nested calls
    /// among them, which [`count`] finishes once it counted the round trips.
    seen: (Vec<super::Counted>, u64),
}

impl Measure {
    /// The window's `figure` per request: a buffer or block one request
    /// grows serves the next, so the window's sum is what each request owes.
    fn per_request(&self, figure: impl Fn(&Allocated) -> u64) -> u64 {
        self.each
            .iter()
            .map(figure)
            .sum::<u64>()
            .div_euclid(self.requests)
    }

    /// The least request's `figure`: what a request of the path allocates
    /// when no read-buffer step falls inside it (#6736).
    fn least(&self, figure: impl Fn(&Allocated) -> u64) -> u64 {
        self.each.iter().map(figure).min().unwrap_or(0)
    }

    /// The lower-quartile request's `figure`, the third smallest of ten or the
    /// fourth of fifteen.
    ///
    /// A request handed a pool connection whose buffers have not grown to
    /// the path's messages yet, or that opens one, grows them inside its
    /// window, 8 KiB a step. Which requests do depends on what the pool hands
    /// out; what a request itself allocates more, every request allocates
    /// more, so the lower quartile still moves with it (#6238).
    fn low(&self, figure: impl Fn(&Allocated) -> u64) -> u64 {
        // NOTE: our own design (#6007), a connection the pool opens inside a request is the
        // pool's work, as its session setup is for the round trips (#5899).
        self.ranked(figure, 4)
    }

    /// The `figure` of the request at `1 / of` of the window, smallest first.
    fn ranked(&self, figure: impl Fn(&Allocated) -> u64, of: usize) -> u64 {
        let mut figures: Vec<u64> = self.each.iter().map(figure).collect();
        figures.sort_unstable();
        figures
            .get(figures.len().div_euclid(of))
            .copied()
            .unwrap_or(0)
    }

    /// The allocations and the peak of each request, for the report.
    fn requests(&self) -> Vec<(u64, i64, u64)> {
        self.each
            .iter()
            .map(|a| (a.count, a.peak, a.bytes))
            .collect()
    }

    /// The conversions of the request's own body and answer, per request.
    fn conversions(&self) -> u64 {
        self.of(|op| !op.starts_with(AUDIT))
    }

    /// The renders of the request's access record, per request.
    fn audit(&self) -> u64 {
        self.of(|op| op.starts_with(AUDIT))
    }

    fn of(&self, keep: impl Fn(&str) -> bool) -> u64 {
        self.conversions
            .iter()
            .filter(|(op, _)| keep(op))
            .map(|(_, n)| n)
            .sum::<u64>()
            .div_euclid(self.requests)
    }
}

/// Whether `relation` is a seal or owing state of either log, which a
/// chainer pass writes once whatever it seals, so how often depends on how
/// the passes fall among the requests.
fn head_relation(relation: &str) -> bool {
    super::wal::pass_relation(relation)
}

/// The row records of the lower-quartile request, and the ledger of the
/// window: `marks` are the WAL positions before the first request and after
/// each one, taken once the chainer had moved that request's entries.
///
/// The figure is what [`super::wal`] counts for an access-log entry, without
/// page maintenance and the chain heads, which fall on a request by timing
/// (#6035), and without the stored bodies, whose compressed size moves with
/// the UUIDs they name ([`super::wal::inline_bodies`], #7324). `times` are
/// the server's instants at the same points as `marks`. The third smallest of
/// ten requests is judged, since an update that finds no room on its page
/// writes the whole row depending on what pruning could clear; what a request
/// itself writes more, every request writes more.
async fn row_records(
    pool: &PgPool,
    marks: &[String],
    times: &[jiff_sqlx::Timestamp],
) -> (u64, String) {
    let (Some(from), Some(to)) = (marks.first(), marks.last()) else {
        return (0, String::new());
    };
    super::wal::flushed(pool, to).await;
    let mut each = Vec::new();
    let mut written = Vec::new();
    let mut bodies = 0;
    for (pair, span) in marks.windows(2).zip(times.windows(2)) {
        let ([before, after], [start, end]) = (pair, span) else {
            continue;
        };
        let body = super::wal::inline_bodies(pool, *start, Some(*end)).await;
        bodies += body;
        let relations: BTreeMap<String, (u64, u64)> = super::wal::by_relation(pool, before, after)
            .await
            .into_iter()
            .filter(|(relation, _, _)| {
                !head_relation(relation) && !super::wal::toast_relation(relation)
            })
            .map(|(relation, bytes, records)| (relation, (bytes, records)))
            .collect();
        each.push(
            relations
                .values()
                .map(|(bytes, _)| bytes)
                .sum::<u64>()
                .saturating_sub(body),
        );
        written.push(relations);
    }
    let mut ledger = format!("  each request: {each:?}\n");
    if each.windows(2).any(|pair| pair.first() != pair.last()) {
        let mut rows = Vec::new();
        for span in times.windows(2) {
            if let [start, end] = span {
                rows.push(window_rows(pool, *start, *end).await);
            }
        }
        for (n, pair) in marks.windows(2).enumerate() {
            if let [before, after] = pair {
                let kinds = super::wal::record_kinds(pool, before, after).await;
                writeln!(ledger, "  request {n}:{kinds}").unwrap();
                writeln!(ledger, "    against request 0: {}", moved(&written, n)).unwrap();
                for line in resized(&rows, n) {
                    writeln!(ledger, "      {line}").unwrap();
                }
                for line in shifted(pool, marks, n).await {
                    writeln!(ledger, "      {line}").unwrap();
                }
            }
        }
    }
    writeln!(
        ledger,
        "  {bodies} B of bodies stored in their rows, left out"
    )
    .unwrap();
    for (relation, bytes, records) in super::wal::by_relation(pool, from, to).await {
        let left_out = if head_relation(&relation) {
            "  (a chain head, left out)"
        } else if super::wal::toast_relation(&relation) {
            "  (stored bodies, left out)"
        } else {
            ""
        };
        writeln!(ledger, "  {bytes:>8} B {records:>5}  {relation}{left_out}").unwrap();
    }
    writeln!(
        ledger,
        "  {} rows updated in place",
        updates_in_place(pool, from, to).await
    )
    .unwrap();
    writeln!(ledger, "{}", super::wal::record_kinds(pool, from, to).await).unwrap();
    each.sort_unstable();
    let judged = each.get(each.len().div_euclid(4)).copied().unwrap_or(0);
    (judged, ledger)
}

/// The node rows of the versions committed from `start` until `end`, by
/// number, type and step, and the access-log entries recorded in that span,
/// each with its columns' stored sizes ([`super::wal::column_sizes`]).
async fn window_rows(
    pool: &PgPool,
    start: jiff_sqlx::Timestamp,
    end: jiff_sqlx::Timestamp,
) -> BTreeMap<String, String> {
    let mut rows = super::wal::column_sizes(
        pool,
        "clinical.node_hot",
        "'node ' || num || ' ' || rm_type || ' ' || path",
        "(vo_id, sys_version) IN (SELECT vo_id, sys_version FROM clinical.version \
          WHERE committed_at >= $1 AND committed_at < $2)",
        start,
        end,
    )
    .await;
    rows.extend(
        super::wal::column_sizes(
            pool,
            "audit.access_log_entry",
            "'access entry ' || row_number() OVER (ORDER BY id)",
            "time_recorded >= $1 AND time_recorded < $2",
            start,
            end,
        )
        .await,
    );
    rows
}

/// The rows of request `n` of `rows` whose column sizes differ from the
/// first request's, each with both (#7848).
fn resized(rows: &[BTreeMap<String, String>], n: usize) -> Vec<String> {
    let (Some(first), Some(this)) = (rows.first(), rows.get(n)) else {
        return Vec::new();
    };
    let mut keys: Vec<&String> = first.keys().chain(this.keys()).collect();
    keys.sort_unstable();
    keys.dedup();
    keys.into_iter()
        .filter_map(|key| {
            let was = first.get(key).map_or("absent", String::as_str);
            let is = this.get(key).map_or("absent", String::as_str);
            (was != is).then(|| format!("{key}: {was} to {is}"))
        })
        .collect()
}

/// The heap records of `clinical.node_hot` that differ between the first
/// request of `marks` and request `n`, by their place in the request (#7848).
async fn shifted(pool: &PgPool, marks: &[String], n: usize) -> Vec<String> {
    let mut requests = Vec::new();
    for at in [0, n] {
        let Some([before, after]) = marks.get(at..at + 2) else {
            return Vec::new();
        };
        requests.push(super::wal::heap_records(pool, "clinical.node_hot", before, after).await);
    }
    let [first, this] = requests.as_slice() else {
        return Vec::new();
    };
    first
        .iter()
        .zip(this)
        .enumerate()
        .filter(|(_, (was, is))| was != is)
        .map(|(row, (was, is))| format!("node record {row}: {was} to {is}"))
        .collect()
}

/// The relations whose row records request `n` of `written` wrote other
/// than the first request did, with the bytes and records of each.
fn moved(written: &[BTreeMap<String, (u64, u64)>], n: usize) -> String {
    let (Some(first), Some(this)) = (written.first(), written.get(n)) else {
        return String::new();
    };
    let none = (0, 0);
    let mut relations: Vec<&String> = first.keys().chain(this.keys()).collect();
    relations.sort_unstable();
    relations.dedup();
    relations
        .into_iter()
        .filter_map(|relation| {
            let (was, records_was) = first.get(relation).unwrap_or(&none);
            let (is, records_is) = this.get(relation).unwrap_or(&none);
            (was != is || records_was != records_is)
                .then(|| format!("{relation} {was} B {records_was} to {is} B {records_is}"))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The rows the window updated in place, outside the chain heads and the
/// catalogs.
///
/// An update is the one row record whose size is not the statement's alone:
/// it is short while the new version fits the old one's page, and where it
/// does not it carries the whole row, a lock record before it and an entry in
/// each index. Which it is depends on the room pruning has left on the page,
/// and so on how long the oldest transaction of the server has been open. The
/// report prints the count so a path's ceiling can be read against it.
async fn updates_in_place(pool: &PgPool, from: &str, to: &str) -> u64 {
    let updates: i64 = sqlx::query_scalar(
        "SELECT /* statement_budget_own */ count(DISTINCT b.start_lsn) \
           FROM pg_get_wal_block_info($1::pg_lsn, $2::pg_lsn) b \
           JOIN pg_class c ON pg_relation_filenode(c.oid) = b.relfilenode \
          WHERE b.reldatabase = (SELECT oid FROM pg_database WHERE datname = current_database()) \
            AND b.resource_manager = 'Heap' \
            AND split_part(b.record_type, '+', 1) IN ('UPDATE', 'HOT_UPDATE') \
            AND c.relkind = 'r' \
            AND c.relname NOT IN ('access_log_seal_state', 'audit_event_seal_state', \
                                  'delivery_frontier') \
            AND c.relnamespace NOT IN \
                ('pg_catalog'::regnamespace, 'information_schema'::regnamespace)",
    )
    .bind(from)
    .bind(to)
    .fetch_one(pool)
    .await
    .expect("pg_walinspect reads");
    u64::try_from(updates).expect("a count")
}

/// Waits [`SETTLE`], then takes and returns the connection of each domain
/// pool, so the measured request meets it idle for less than the pool's
/// idle probe (`ferroehr::db::pool::IDLE_PROBE`) and sends no probe of its
/// own, with its read buffer at the start of a fresh region ([`ALIGN`]), and
/// with the thread's bag of deferred frees at the same fill.
///
/// The caches' tables (`moka`) free what they replace through
/// `crossbeam-epoch`, which keeps each thread's deferred frees in a bag of
/// 64 and allocates a 2072-byte node as it seals a full one. How full the bag
/// is depends on every task the thread ran before, so without this step the
/// seal falls on a request by chance (#7757). A flush cannot empty it, as
/// the collection a flush runs defers the frees of the bags it takes, so
/// `settle` defers no-ops until one seals the bag, which then holds that one.
async fn settle(pools: &DomainPools) {
    tokio::time::sleep(SETTLE).await;
    for domain in Domain::ALL {
        let mut conn = ferroehr::db::acquire::acquire(pools.get(domain))
            .await
            .expect("the kept connection");
        sqlx::query(ALIGN)
            .execute(&mut *conn)
            .await
            .expect("the aligning read");
        drop(conn);
    }
    let guard = crossbeam_epoch::pin();
    let sealed =
        (0..=BAG).any(|_| allocation_counter::measure(|| guard.defer(|| ())).count_total > 0);
    assert!(sealed, "{} deferred no-ops sealed no bag", BAG + 1);
}

/// The deferred functions a thread's bag of `crossbeam-epoch` holds.
const BAG: usize = 64;

/// A row longer than sqlx's 8 KiB read region, which the connection reads
/// into a region of its own, so the next message starts a fresh one and
/// each request meets the same read buffer whatever the connection read
/// before (#6706).
const ALIGN: &str = "SELECT /* statement_budget_own */ repeat('x', 65536)";

/// Measures the [`Path::requests`] of `path`.
async fn measure(
    app: &Router,
    pool: &PgPool,
    pools: &DomainPools,
    wire: Option<&super::wire::Wire>,
    world: &World,
    counter: &Counter,
    path: Path,
) -> Measure {
    world.warm(app, path).await;
    let requests = path.requests();
    drained(pool).await;
    let evicted = testkit::statements::statement_window(pool)
        .await
        .expect("the statement counts reset");
    *counter.0.lock().unwrap() = Counts::default();
    let keeper = super::wal::Keeper::hold(pool).await;
    let mut marks = vec![super::wal::insert_lsn(pool).await];
    let mut times = vec![super::wal::now(pool).await];
    let mut out = Measure {
        requests,
        ..Measure::default()
    };
    if let Some(wire) = wire {
        drop(wire.take());
    }
    for n in 0..requests {
        let n = usize::try_from(WARM + n).unwrap();
        let call = world.call(path, n);
        settle(pools).await;
        if let Some(wire) = wire {
            drop(wire.take());
        }
        let mut allocated = Allocated {
            polls: Vec::with_capacity(4096),
            ..Allocated::default()
        };
        let (status, headers, body) = Measured {
            inner: Box::pin(
                exchange(app, call.request()).instrument(tracing::info_span!(PATH_SPAN)),
            ),
            into: &mut allocated,
        }
        .await;
        assert!(
            status.is_success(),
            "{}: {status} {}",
            path.name(),
            String::from_utf8_lossy(&body)
        );
        world.observe(path, n, &headers);
        out.each.push(allocated);
        drained(pool).await;
        marks.push(super::wal::insert_lsn(pool).await);
        times.push(super::wal::now(pool).await);
        if let Some(wire) = wire {
            let moved = wire.take();
            out.wire_each.push(moved.total().bytes());
            out.wire.merge(&moved);
        }
    }
    let statements = counted(pool).await;
    let nested: u64 = statements
        .iter()
        .filter(|s| !s.toplevel)
        .map(|s| s.calls)
        .sum();
    let notifies: u64 = statements
        .iter()
        .filter(|s| s.query.contains("pg_notify"))
        .map(|s| s.calls)
        .sum();
    let costs = std::mem::take(&mut *counter.0.lock().unwrap());
    (out.wal, out.wal_ledger) = row_records(pool, &marks, &times).await;
    keeper.release().await;
    testkit::statements::assert_statements_kept(pool, evicted)
        .await
        .expect("no statement evicted while the test counted them");
    out.conversions = costs.conversions.clone();
    out.pings = costs.pings.div_euclid(requests);
    out.notifies = notifies.div_euclid(requests);
    out.seen = (statements, nested);
    if counter.counting() {
        finish(&mut out, &costs, requests);
    }
    out
}

/// Finishes `m` with the round trips `counts` saw over `requests` requests,
/// and the nested statements of its window past the background rounds'.
fn finish(m: &mut Measure, counts: &Counts, requests: u64) {
    let (statements, nested) = std::mem::take(&mut m.seen);
    let background = background(&statements, counts.resolves);
    m.round_trips = counts.round_trips.div_euclid(requests);
    m.nested = nested.saturating_sub(background).div_euclid(requests);
    m.statements =
        sent_ledger(&counts.sent, requests) + &nested_ledger(&statements, nested, background);
}

/// Counts the round trips of `path` into `m`, its costs window measured
/// ([`measure`]), and the nested statements the window ran past the
/// background rounds' (#7611).
///
/// The round trips are counted on requests of their own, with the
/// `sqlx::query` events on, after every window a test measures costs in, so
/// the rows those requests write reach no costs window.
async fn count(
    (app, pool, pools): (&Router, &PgPool, &DomainPools),
    world: &World,
    counter: &Counter,
    path: Path,
    m: &mut Measure,
) {
    let counts = count_round_trips(app, pool, pools, world, counter, path).await;
    finish(m, &counts, path.requests());
}

/// The [`Path::requests`] of `path` after the warm ones, with the
/// `sqlx::query` events on: what [`Counter`] counted, round trips and token
/// resolutions among them. They follow the window [`measure`] takes its costs
/// in, with the events off there (#7611), and send the next fixtures.
async fn count_round_trips(
    app: &Router,
    pool: &PgPool,
    pools: &DomainPools,
    world: &World,
    counter: &Counter,
    path: Path,
) -> Counts {
    drained(pool).await;
    *counter.0.lock().unwrap() = Counts::default();
    counter.statements(true);
    let requests = path.requests();
    for n in 0..requests {
        let n = usize::try_from(WARM + requests + n).unwrap();
        settle(pools).await;
        let (status, headers, body) = exchange(app, world.call(path, n).request())
            .instrument(tracing::info_span!(PATH_SPAN))
            .await;
        assert!(
            status.is_success(),
            "{}: {status} {}",
            path.name(),
            String::from_utf8_lossy(&body)
        );
        world.observe(path, n, &headers);
    }
    counter.statements(false);
    std::mem::take(&mut *counter.0.lock().unwrap())
}

/// The round trips of a window by their statement, per request.
fn sent_ledger(sent: &BTreeMap<String, u64>, requests: u64) -> String {
    let mut out = format!("round trips by statement over {requests} requests:\n");
    for (statement, n) in sent {
        writeln!(out, "  {n:>5}  {statement}").unwrap();
    }
    out
}

/// The nested statements of a window, and what the background rounds take
/// out of their count.
fn nested_ledger(statements: &[super::Counted], nested: u64, background: u64) -> String {
    let mut out = format!("{nested} nested, {background} of them the background rounds'\n");
    for s in statements {
        let chain = s.toplevel && s.query.contains("_chain_");
        if !s.toplevel || chain {
            let level = if s.toplevel { "top" } else { "nested" };
            let text: String = s.query.chars().take(140).collect();
            writeln!(out, "  {level:>6} {:>4}  {text}", s.calls).unwrap();
        }
    }
    out
}

/// The median of `figures`.
fn median(figures: &[u64]) -> u64 {
    let mut figures = figures.to_vec();
    figures.sort_unstable();
    figures
        .get(figures.len().div_euclid(2))
        .copied()
        .unwrap_or(0)
}

/// The database wire of a window by statement, per request: calls, bytes
/// sent and bytes received.
fn wire_ledger(m: &Measure) -> String {
    let total = m.wire.total();
    let mut out = format!(
        "database wire per request (each request {:?}): {} B sent, {} B received; \
         by statement, the calls over {} requests and the bytes per request:\n",
        m.wire_each,
        total.sent.div_euclid(m.requests),
        total.received.div_euclid(m.requests),
        m.requests,
    );
    let mut lines: Vec<_> = m
        .wire
        .own
        .iter()
        .map(|line| ("", line))
        .chain(m.wire.background.iter().map(|line| ("(background) ", line)))
        .collect();
    lines.sort_by_key(|(_, (_, tally))| std::cmp::Reverse(tally.bytes()));
    for (apart, (statement, tally)) in lines {
        let text: String = apart.chars().chain(statement.chars()).take(160).collect();
        writeln!(
            out,
            "  {:>5} calls {:>8} B sent {:>8} B received  {text}",
            tally.calls,
            tally.sent.div_euclid(m.requests),
            tally.received.div_euclid(m.requests),
        )
        .unwrap();
    }
    out
}

/// Whether `measured` passes `ceiling`, and the cell that reports it.
fn judged(measured: u64, ceiling: u64) -> (bool, String) {
    (measured <= ceiling, format!("{measured} (<= {ceiling})"))
}

/// Whether the allocation and peak ceilings gate this build: they are the
/// figures an uninstrumented Linux build measures, and another allocator or
/// the coverage instrumentation (`--cfg coverage`) counts and holds more.
// NOTE: #6338 and #6387 gate allocations on uninstrumented Linux; other builds print them.
pub(super) const ALLOCATIONS_GATED: bool = cfg!(all(target_os = "linux", not(coverage)));

/// [`judged`] for an allocation count or a peak, which passes where
/// [`ALLOCATIONS_GATED`] is false and reports the measured figure beside its
/// ceiling there.
fn judged_allocations(measured: u64, ceiling: u64) -> (bool, String) {
    if ALLOCATIONS_GATED {
        judged(measured, ceiling)
    } else {
        (
            true,
            format!("{measured} (ceiling {ceiling}, gated on uninstrumented Linux)"),
        )
    }
}

/// Measures every path of [`Path::ALL`] in the order of [`BUDGETS`] over the
/// router `app`, counting the database wire through `wire` when one is given.
async fn measure_all(
    app: &Router,
    pool: &PgPool,
    pools: &DomainPools,
    svc: &ferroehr::service::FerroEhrService,
    wire: Option<&super::wire::Wire>,
    counter: &Counter,
) -> Vec<(&'static Budget, Measure)> {
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .execute(pool)
        .await
        .expect("pg_stat_statements: the server loads it (shared_preload_libraries)");
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_walinspect")
        .execute(pool)
        .await
        .expect("pg_walinspect: a contrib module the server ships");
    super::wal::kept(pool).await;
    let world = World::build(app).await;
    let mut measured = Vec::with_capacity(BUDGETS.len());
    for budget in &BUDGETS {
        let path = budget.path;
        world.prepare(app, svc, path).await;
        let m = Box::pin(measure(app, pool, pools, wire, &world, counter, path)).await;
        measured.push((budget, m));
    }
    for (budget, m) in &mut measured {
        Box::pin(count((app, pool, pools), &world, counter, budget.path, m)).await;
    }
    measured
}

/// Every hot path stays within its budget, and the report names what each
/// one measured.
#[tokio::test]
async fn every_hot_path_stays_within_its_budget() {
    let counter = Counter::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(counter.clone()));
    // The budgets count what a release build does, without the debug reference cells.
    ferroehr::aql::sql::without_reference_cells();
    let (_db, pool, svc, app, pools) = Box::pin(super::steady()).await;
    let measured = Box::pin(measure_all(&app, &pool, &pools, &svc, None, &counter)).await;
    let mut report = String::from(
        "path | conversions | audit renders | least allocations | allocations | alloc KiB | peak KiB | round trips | nested | notifies | WAL B | release pings\n",
    );
    let mut ledger = String::new();
    let mut statements = String::new();
    let mut over = Vec::new();
    for (budget, m) in &measured {
        let path = budget.path;
        let least = m.least(|a| a.count);
        let allocations = m.per_request(|a| a.count);
        let kib = m.per_request(|a| a.bytes).div_euclid(1024);
        let peak = m.low(|a| u64::try_from(a.peak.max(0)).unwrap());
        let cells = [
            ("conversions", judged(m.conversions(), budget.conversions)),
            (
                "allocations",
                judged_allocations(allocations, budget.allocations),
            ),
            ("least allocations", judged_allocations(least, budget.least)),
            ("peak bytes", judged_allocations(peak, budget.peak_bytes)),
            ("round trips", judged(m.round_trips, budget.round_trips)),
            ("nested statements", judged(m.nested, budget.nested)),
            ("notifies", judged(m.notifies, budget.notifies)),
            ("WAL bytes", judged(m.wal, budget.wal)),
            ("release pings", judged(m.pings, budget.pings)),
        ];
        for (what, (ok, cell)) in &cells {
            if !ok {
                over.push(format!("{}: {what} {cell}", path.name()));
            }
        }
        writeln!(
            report,
            "{} | {} | {} | {} | {} | {kib} | {} | {} | {} | {} | {} | {}",
            path.name(),
            cells[0].1.1,
            m.audit(),
            cells[2].1.1,
            cells[1].1.1,
            peak.div_euclid(1024),
            cells[4].1.1,
            cells[5].1.1,
            cells[6].1.1,
            cells[7].1.1,
            cells[8].1.1,
        )
        .unwrap();
        let ops: Vec<String> = m
            .conversions
            .iter()
            .map(|(op, n)| format!("{op}={}", n.div_euclid(m.requests)))
            .collect();
        writeln!(ledger, "{}: {}", path.name(), ops.join(", ")).unwrap();
        for (n, each) in m.each.iter().enumerate() {
            let cells: Vec<String> = each
                .polls
                .iter()
                .map(|(c, b, ready)| format!("{c}/{b}{}", if *ready { "R" } else { "" }))
                .collect();
            writeln!(
                statements,
                "POLLS {} #{n} {} {}: {}",
                path.name(),
                each.count,
                each.polls.len(),
                cells.join(" ")
            )
            .unwrap();
        }
        writeln!(
            statements,
            "{}: allocations, peak and bytes of each request {:?}\n{}row records by relation:\n{}",
            path.name(),
            m.requests(),
            m.statements,
            m.wal_ledger
        )
        .unwrap();
    }
    eprintln!(
        "{report}\nconversions per request by op:\n{ledger}\nnested statements over each path's \
         window:\n{statements}"
    );
    assert!(
        over.is_empty(),
        "a hot path exceeds its budget: {over:?}\n{report}\n{ledger}\n{statements}"
    );
    assert_eq!(BUDGETS.len(), Path::ALL.len(), "every path has its budget");
}

/// Every hot path stays within the bytes its budget allows it over the
/// database wire, both directions together (#6244), and the report names
/// what each statement moved.
///
/// The server reaches the database through a [`super::wire::Wire`] relay,
/// which delays every exchange a little and so moves how a request's buffers
/// grow: its other figures are judged by
/// [`every_hot_path_stays_within_its_budget`], over a direct connection.
#[tokio::test]
async fn every_hot_path_stays_within_its_wire_budget() {
    let counter = Counter::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(counter.clone()));
    ferroehr::aql::sql::without_reference_cells();
    let (_db, pool, svc, app, pools, wire) = Box::pin(super::wired()).await;
    let measured = Box::pin(measure_all(
        &app,
        &pool,
        &pools,
        &svc,
        Some(&wire),
        &counter,
    ))
    .await;
    let mut report = String::from("path | wire B | sent B | received B\n");
    let mut ledgers = String::new();
    let mut over = Vec::new();
    for (budget, m) in &measured {
        let path = budget.path;
        let (ok, cell) = judged(median(&m.wire_each), budget.wire);
        if !ok {
            over.push(format!("{}: wire bytes {cell}", path.name()));
        }
        let total = m.wire.total();
        writeln!(
            report,
            "{} | {cell} | {} | {}",
            path.name(),
            total.sent.div_euclid(m.requests),
            total.received.div_euclid(m.requests),
        )
        .unwrap();
        writeln!(ledgers, "{}: {}", path.name(), wire_ledger(m)).unwrap();
    }
    eprintln!("{report}\n{ledgers}");
    assert!(
        over.is_empty(),
        "a hot path exceeds its wire budget: {over:?}\n{report}\n{ledgers}"
    );
}

/// The bytes and records `relation` wrote over a window, from its line in
/// [`Measure::wal_ledger`].
fn relation_wal(m: &Measure, relation: &str) -> (u64, u64) {
    m.wal_ledger
        .lines()
        .find_map(|line| {
            let mut words = line.split_whitespace();
            let bytes = words.next()?.parse().ok()?;
            let _unit = words.next()?;
            let records = words.next()?.parse().ok()?;
            (words.next()? == relation).then_some((bytes, records))
        })
        .unwrap_or_default()
}

/// `root` posts `body` as JSON to `uri`; the object id of what it created.
async fn created(app: &Router, uri: String, body: String) -> String {
    let (status, headers, answer) = plain(
        app,
        &Call {
            method: "POST",
            uri,
            user: "root",
            accept: JSON,
            headers: Vec::new(),
            body: Some((JSON, body)),
        },
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    object_id(&headers)
}

/// `count` EHRs, each of a patient `PERSON` whose care fact in `pool` names
/// the episode `H|C-17`, which [`episode_ips`] names (#6412): the fact the
/// declared-episode rule reads, written as a relationship commit derives it.
async fn cared_ehrs(app: &Router, pool: &PgPool, count: usize) -> Vec<(String, String)> {
    let reference = |id: &str| {
        serde_json::json!({ "_type": "PARTY_REF", "namespace": "demographic", "type": "PERSON",
            "id": { "_type": "HIER_OBJECT_ID", "value": id } })
    };
    let mut ehrs = Vec::new();
    for _ in 0..count {
        let patient = created(
            app,
            format!("{BASE}/demographic/person"),
            demographic_fixture("person"),
        )
        .await;
        sqlx::query(
            "INSERT INTO party.binding_caller_fact (holder_id, ordinal, kind, party_id, \
                 target_id, target_kind, terminology_id, code_string, provider_issuer, \
                 provider_id, lifecycle_state, role_validity, validity, episode_issuer, \
                 episode_id) \
             VALUES ($1, 0, 'under_care_of', $2::uuid, $3, 'GROUP', 'HL7_ParticipationType', \
                 'ATND', 'urn:example:providers', 'hospital', '532', '(,)', \
                 '[2026-11-01,2027-11-01)', 'H', 'C-17')",
        )
        .bind(uuid::Uuid::now_v7())
        .bind(&patient)
        .bind(uuid::Uuid::now_v7())
        .execute(pool)
        .await
        .expect("the care fact");
        let status = serde_json::json!({ "_type": "EHR_STATUS",
            "archetype_node_id": "openEHR-EHR-EHR_STATUS.generic.v1",
            "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
                "archetype_id": { "_type": "ARCHETYPE_ID",
                    "value": "openEHR-EHR-EHR_STATUS.generic.v1" } },
            "name": { "_type": "DV_TEXT", "value": "EHR Status" },
            "subject": { "_type": "PARTY_SELF", "external_ref": reference(&patient) },
            "is_queryable": true, "is_modifiable": true });
        let (code, headers, answer) = plain(
            app,
            &Call {
                method: "POST",
                uri: format!("{BASE}/ehr"),
                user: "root",
                accept: JSON,
                headers: Vec::new(),
                body: Some((JSON, status.to_string())),
            },
        )
        .await;
        assert_eq!(code, StatusCode::CREATED, "the EHR: {answer}");
        let ehr = headers
            .get(header::LOCATION)
            .and_then(|location| location.to_str().ok())
            .and_then(|location| location.rsplit('/').next())
            .expect("the EHR's location")
            .to_owned();
        ehrs.push((ehr, String::new()));
    }
    ehrs
}

/// A commit placed in an episode its subject's care relationship names costs
/// no round trip, no nested statement and no row more than its unplaced twin
/// while the copies hold the EHR and its subject, and one round trip more,
/// the care copy's read of the subject's relationships, when they do not; at
/// most 64 WAL bytes in its head row and, held, 17 allocations: the
/// placement read before the transaction and the episode keys (#6413, #6412,
/// #6478). The node indexes split
/// their pages as they fill, so the head row is judged on its own, and the
/// pair is judged on its second window, after each path's first.
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one scenario of a placed commit and its twin, held and fresh"
)]
async fn a_placed_commit_costs_its_projection_alone() {
    let counter = Counter::default();
    counter.statements(true);
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(counter.clone()));
    ferroehr::aql::sql::without_reference_cells();
    let (_db, pool, _svc, app, pools) = Box::pin(super::steady()).await;
    for extension in ["pg_stat_statements", "pg_walinspect"] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE EXTENSION IF NOT EXISTS {extension}"
        )))
        .execute(&pool)
        .await
        .expect("the extension");
    }
    super::wal::kept(&pool).await;
    let mut world = World::build(&app).await;
    world.ehrs = cared_ehrs(&app, &pool, EHRS).await;
    let mut twin = Measure::default();
    let mut placed = Measure::default();
    for _ in 0..2 {
        twin = Box::pin(measure(
            &app,
            &pool,
            &pools,
            None,
            &world,
            &counter,
            Path::CommitTwin,
        ))
        .await;
        placed = Box::pin(measure(
            &app,
            &pool,
            &pools,
            None,
            &world,
            &counter,
            Path::CommitPlaced,
        ))
        .await;
    }
    let (twin_allocations, placed_allocations) = (twin.low(|a| a.count), placed.low(|a| a.count));
    let report = format!(
        "twin: {} round trips, {} nested, {} WAL B, {twin_allocations} allocations\n\
         placed: {} round trips, {} nested, {} WAL B, {placed_allocations} allocations\n\
         twin rows:\n{}\nplaced rows:\n{}\ntwin statements:\n{}\nplaced statements:\n{}",
        twin.round_trips,
        twin.nested,
        twin.wal,
        placed.round_trips,
        placed.nested,
        placed.wal,
        twin.wal_ledger,
        placed.wal_ledger,
        twin.statements,
        placed.statements
    );
    eprintln!("{report}");
    assert_eq!(placed.round_trips, twin.round_trips, "{report}");
    assert_eq!(placed.nested, twin.nested, "{report}");
    for relation in ["version_hot", "node_hot", "vo_head"] {
        assert_eq!(
            relation_wal(&placed, relation).1,
            relation_wal(&twin, relation).1,
            "{relation} records\n{report}"
        );
    }
    let head = |m: &Measure| relation_wal(m, "vo_head").0.div_euclid(REQUESTS);
    assert!(head(&placed) <= head(&twin) + 64, "{report}");
    assert!(placed_allocations <= twin_allocations + 17, "{report}");

    let fresh = usize::try_from(WARM + REQUESTS).unwrap();
    world.ehrs = cared_ehrs(&app, &pool, fresh).await;
    let fresh_twin = Box::pin(measure(
        &app,
        &pool,
        &pools,
        None,
        &world,
        &counter,
        Path::CommitTwin,
    ))
    .await;
    world.ehrs = cared_ehrs(&app, &pool, fresh).await;
    let fresh_placed = Box::pin(measure(
        &app,
        &pool,
        &pools,
        None,
        &world,
        &counter,
        Path::CommitPlaced,
    ))
    .await;
    let report = format!(
        "fresh twin: {} round trips, {} allocations\nfresh placed: {} round trips, {} allocations\n\
         {}\n{}",
        fresh_twin.round_trips,
        fresh_twin.low(|a| a.count),
        fresh_placed.round_trips,
        fresh_placed.low(|a| a.count),
        fresh_twin.statements,
        fresh_placed.statements
    );
    eprintln!("{report}");
    assert_eq!(
        fresh_placed.round_trips,
        fresh_twin.round_trips + 1,
        "{report}"
    );
    assert_eq!(fresh_placed.nested, fresh_twin.nested, "{report}");
}

/// A read under an episode scope selects the head's episodes in the
/// statement it already runs (#6416): no round trip and no nested statement
/// more, the one column's value on the wire, at most 16 bytes, and at most
/// two allocations more. Each side is judged on its second window.
#[tokio::test]
async fn a_read_under_an_episode_scope_selects_one_column_more() {
    let counter = Counter::default();
    counter.statements(true);
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(counter.clone()));
    ferroehr::aql::sql::without_reference_cells();
    let (_db, pool, _svc, app, pools, wire) = Box::pin(super::wired()).await;
    for extension in ["pg_stat_statements", "pg_walinspect"] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE EXTENSION IF NOT EXISTS {extension}"
        )))
        .execute(&pool)
        .await
        .expect("the extension");
    }
    super::wal::kept(&pool).await;
    let world = World::build(&app).await;
    let window = |path| {
        Box::pin(measure(
            &app,
            &pool,
            &pools,
            Some(&wire),
            &world,
            &counter,
            path,
        ))
    };
    let mut plain = Measure::default();
    for _ in 0..2 {
        plain = window(Path::ReadJson).await;
    }
    let scope: openehr_rm::draft::access_control::access_control::access_directive_settings::AccessDirectiveSettings =
        serde_json::from_value(serde_json::json!({
            "_type": "ACCESS_DIRECTIVE_SETTINGS",
            "default_access": { "_type": "DV_CODED_TEXT", "value": "open",
                "defining_code": { "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr_access" },
                    "code_string": "open" } },
            "directives": [{
                "_type": "ACCESS_DIRECTIVE",
                "name": { "_type": "DV_TEXT", "value": "an episode" },
                "archetype_node_id": "at0001",
                "kind": { "_type": "DV_CODED_TEXT", "value": "restriction",
                    "defining_code": { "_type": "CODE_PHRASE",
                        "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr_access" },
                        "code_string": "restriction" } },
                "effect": { "_type": "DV_CODED_TEXT", "value": "deny",
                    "defining_code": { "_type": "CODE_PHRASE",
                        "terminology_id": { "_type": "TERMINOLOGY_ID",
                            "value": "HL7_ConsentProvisionType" },
                        "code_string": "deny" } },
                "emergency_override": false,
                "data": [{ "_type": "ACCESS_DATA_SCOPE", "episodes": [{
                    "_type": "DV_IDENTIFIER", "issuer": "urn:example:hospital", "id": "D-4" }] }]
            }]
        }))
        .expect("the settings decode");
    ferroehr::access_eval::episodes::note_settings(&scope);
    assert!(ferroehr::access_eval::episodes::selected());
    let mut scoped = Measure::default();
    for _ in 0..2 {
        scoped = window(Path::ReadJson).await;
    }
    let (plain_wire, scoped_wire) = (median(&plain.wire_each), median(&scoped.wire_each));
    let (plain_allocations, scoped_allocations) = (plain.low(|a| a.count), scoped.low(|a| a.count));
    let report = format!(
        "plain: {} round trips, {} nested, {plain_wire} wire B, {plain_allocations} allocations\n\
         scoped: {} round trips, {} nested, {scoped_wire} wire B, {scoped_allocations} allocations",
        plain.round_trips, plain.nested, scoped.round_trips, scoped.nested,
    );
    eprintln!("{report}");
    assert_eq!(scoped.round_trips, plain.round_trips, "{report}");
    assert_eq!(scoped.nested, plain.nested, "{report}");
    assert!(
        scoped_wire > plain_wire && scoped_wire <= plain_wire + 16,
        "{report}"
    );
    assert!(scoped_allocations <= plain_allocations + 2, "{report}");
}

/// The allocations a read of a composition in an EHR whose subject names a
/// `PERSON` under care may make beyond the same read in an EHR that names
/// none (#6478).
const SUBJECT_READ_ALLOCATIONS: u64 = 9;

/// A read of a composition in an EHR whose subject names a `PERSON` under
/// care takes no copy of the EHR's access entry: the access copy and the
/// judgement share it (#6478). It is judged against the same read in the
/// budget world's EHRs, which name no subject, measured in the same run.
#[tokio::test]
async fn a_read_in_an_ehr_with_a_subject_stays_within_its_allocations() {
    let counter = Counter::default();
    counter.statements(true);
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(counter.clone()));
    ferroehr::aql::sql::without_reference_cells();
    let (_db, pool, _svc, app, pools) = Box::pin(super::steady()).await;
    for extension in ["pg_stat_statements", "pg_walinspect"] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE EXTENSION IF NOT EXISTS {extension}"
        )))
        .execute(&pool)
        .await
        .expect("the extension");
    }
    super::wal::kept(&pool).await;
    let mut world = World::build(&app).await;
    let mut ehrs = cared_ehrs(&app, &pool, EHRS).await;
    for (ehr, vo) in &mut ehrs {
        *vo = created(
            &app,
            format!("{BASE}/ehr/{ehr}/composition"),
            common::ips_canonical_composition().to_string(),
        )
        .await;
    }
    let plain_ehrs = world.ehrs.clone();
    let mut plain = Measure::default();
    let mut subject = Measure::default();
    for _ in 0..2 {
        world.ehrs.clone_from(&plain_ehrs);
        plain = Box::pin(measure(
            &app,
            &pool,
            &pools,
            None,
            &world,
            &counter,
            Path::ReadJson,
        ))
        .await;
        world.ehrs.clone_from(&ehrs);
        subject = Box::pin(measure(
            &app,
            &pool,
            &pools,
            None,
            &world,
            &counter,
            Path::ReadJson,
        ))
        .await;
    }
    let (plain_allocations, subject_allocations) =
        (plain.low(|a| a.count), subject.low(|a| a.count));
    let report = format!(
        "read JSON: {} round trips, {plain_allocations} allocations\n\
         read JSON, subject: {} round trips, {subject_allocations} allocations\n{}",
        plain.round_trips, subject.round_trips, subject.statements
    );
    eprintln!("{report}");
    assert_eq!(subject.round_trips, plain.round_trips, "{report}");
    assert!(
        subject_allocations <= plain_allocations + SUBJECT_READ_ALLOCATIONS,
        "{report}"
    );
}
