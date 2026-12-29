// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferroehr config check`: whether the server would start on a configuration,
//! and what it would warn of. No openEHR spec governs configuration: our own
//! design.

use std::path::Path;

use ferroehr::config::FerroEhrConfig;
use ferroehr::config::binding::BindingPosture;
use ferroehr::config::deployment::{DatabaseFacts, DeploymentPosture};
use ferroehr_rest::config::AppConfig;

/// `ferroehr config check`: loads and validates the configuration, then prints
/// it with every secret redacted and where each key came from.
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "the config check subcommand's PURPOSE is console output \
              (.claude/rules/reliability.md §tools)"
)]
pub(crate) fn run(config: Option<&Path>, set: &[(String, String)]) -> anyhow::Result<()> {
    let (loaded, cfg) = ferroehr::config::load_with_provenance(config, set)?;
    cfg.validate()?;
    ferroehr::config::auth::require_mechanism(&cfg.auth.shared)?;
    ferroehr_rest::scim::endpoint::check(&AppConfig::from(&cfg))?;
    let rendered = ferrohealth_config::report::check_report(&loaded)?;
    print!("{rendered}");
    // The resolved placement of the four storage domains, so an operator can see whether the
    // deployment they configured is the one the server would run. It names no DSN.
    println!("{}", cfg.database.layout().describe());
    if cfg.database.is_dev_default() {
        eprintln!(
            "note: [database] url is the built-in DEVELOPMENT DEFAULT; set it for any \
             non-dev deployment."
        );
    }
    if let Some(warning) = BindingPosture::of(&cfg).personless_warning() {
        eprintln!("warning: {warning}");
    }
    refuse_declared(&cfg)?;
    eprintln!("configuration OK");
    Ok(())
}

/// Refuses a deployment for what its configuration alone says, before a database is
/// reached and a migration applied that the release before would not start on.
///
/// # Errors
/// The refusal, listing each open gap with its finding and remedy.
pub(crate) fn refuse_declared(config: &FerroEhrConfig) -> anyhow::Result<()> {
    let posture = DeploymentPosture::evaluate(config, &DatabaseFacts::default());
    if posture.permits_boot() {
        return Ok(());
    }
    Err(DeploymentRefused(posture.refusal_message()).into())
}

/// The refusal of a deployment, which lists each open gap.
#[derive(Debug)]
pub(crate) struct DeploymentRefused(String);

impl std::fmt::Display for DeploymentRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DeploymentRefused {}
