// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferroehr audit-delivery …`: what each sink of the audit records has
//! received, and the records it refused.
//!
//! No openEHR spec governs audit delivery: our own design (#6242).

use std::path::Path;

use clap::Subcommand;
use ferroehr::service::operator::Act;
use ferroehr::system_log::event::{EventActionCode, ObjectClass};
use ferroehr::system_log::store::delivery::ParkedAct;

use crate::operator::Operator;

/// One record a sink refused.
#[derive(Debug, Clone, clap::Args)]
pub struct Parked {
    /// The sink, `fhir_feed` or `syslog`.
    #[arg(long, value_name = "SINK")]
    pub sink: String,
    /// The log the record is in, `system` or `access_log`.
    #[arg(long, value_name = "LOG")]
    pub chain: String,
    /// The record's id in that log, as `list` prints it.
    #[arg(long, value_name = "ID")]
    pub record_id: i64,
    /// Who runs it.
    #[command(flatten)]
    pub operator: Operator,
}

/// `ferroehr audit-delivery …` subcommands.
#[derive(Debug, Subcommand)]
pub enum AuditDeliveryCmd {
    /// Print each sink as JSON: what it received, why it receives nothing now,
    /// how far it is behind, and the records it refused.
    List {
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
    /// Offer a refused record to its sink again.
    Retry(Parked),
    /// Offer every refused record to its sink again.
    RetryAll {
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
    /// Give up on a refused record. The sink never receives it; it stays in
    /// the store.
    Dismiss(Parked),
    /// Remove a sink's position and its refused records: a sink the
    /// configuration no longer names, or one to start again from the records
    /// written after the server next starts.
    Forget {
        /// The sink, `fhir_feed` or `syslog`.
        #[arg(long, value_name = "SINK")]
        sink: String,
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
}

/// Runs one `ferroehr audit-delivery …` subcommand.
///
/// # Errors
/// A sink, log or record that is not there, no local audit store, or a
/// failure of the store.
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "the subcommand's PURPOSE is console output (.claude/rules/reliability.md §tools)"
)]
pub async fn run(
    cmd: &AuditDeliveryCmd,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    let (AuditDeliveryCmd::List { operator }
    | AuditDeliveryCmd::Retry(Parked { operator, .. })
    | AuditDeliveryCmd::RetryAll { operator }
    | AuditDeliveryCmd::Dismiss(Parked { operator, .. })
    | AuditDeliveryCmd::Forget { operator, .. }) = cmd;
    let act = |operation, action| Act {
        operation,
        action,
        object: ObjectClass::ApplicationActivity,
        object_id: None,
    };
    let done = crate::operator::run(operator, file, sets, async |session, _| {
        let service = &session.service;
        Ok(match cmd {
            AuditDeliveryCmd::List { .. } => {
                let act = act("admin_audit_delivery", EventActionCode::Read);
                let view = session.act(act, service.audit_delivery()).await?;
                println!("{}", serde_json::to_string_pretty(&view)?);
                format!("{} refused records", view.parked.len())
            }
            AuditDeliveryCmd::Retry(one) => {
                let act = act("admin_retry_parked_audit_record", EventActionCode::Update);
                let work = service.act_on_parked_audit_record(
                    ParkedAct::Retry,
                    &one.sink,
                    &one.chain,
                    one.record_id,
                );
                session.act(act, work).await?;
                format!("record {} is offered to {} again", one.record_id, one.sink)
            }
            AuditDeliveryCmd::RetryAll { .. } => {
                let act = act("admin_retry_parked_audit_record", EventActionCode::Update);
                let work = service.retry_every_parked_audit_record();
                let retried = session.act(act, work).await?;
                format!("{retried} records are offered again")
            }
            AuditDeliveryCmd::Dismiss(one) => {
                let act = act("admin_dismiss_parked_audit_record", EventActionCode::Update);
                let work = service.act_on_parked_audit_record(
                    ParkedAct::Dismiss,
                    &one.sink,
                    &one.chain,
                    one.record_id,
                );
                session.act(act, work).await?;
                format!("{} never receives record {}", one.sink, one.record_id)
            }
            AuditDeliveryCmd::Forget { sink, .. } => {
                let act = act("admin_forget_audit_sink", EventActionCode::Delete);
                let (cursors, parked) = session.act(act, service.forget_audit_sink(sink)).await?;
                format!("forgot {sink}: {cursors} positions and {parked} refused records")
            }
        })
    })
    .await?;
    eprintln!("{done}");
    Ok(())
}
