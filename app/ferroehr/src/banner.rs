// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The startup ASCII-art banner printed to stdout before the structured
//! startup logs.
//!
//! No openEHR spec governs this — it is our own presentation. The layout is
//! the family's (`ferrohealth_server::build_info::banner`: the wordmark, the
//! build line, then the facts as a list), printed only when the console renders
//! `pretty`. The wordmark is a fixed, hand-committed static string (generated
//! once with a `FIGlet` "standard" font and vendored here), the load-bearing
//! spec pins are read from [`crate::telemetry::provenance`] — the derived
//! crate-version constants — never re-typed here, and FerroEHR adds the
//! sandbox notice below the facts.

use std::fmt::Write as _;

use ferrohealth_server::build_info::{BuildInfo, banner};
use ferrohealth_telemetry::section::Rendering;

use crate::manufacturer::MANUFACTURER;

/// The `FerroEHR` ASCII wordmark (`FIGlet` "standard" font, five lines,
/// ≤ 55 columns). A raw string so the backslashes/quotes in the art are
/// literal.
const WORDMARK: &str = r"
 _____                   _____ _   _ ____
|  ___|__ _ __ _ __ ___ | ____| | | |  _ \
| |_ / _ \ '__| '__/ _ \|  _| | |_| | |_) |
|  _|  __/ |  | | | (_) | |___|  _  |  _ <
|_|  \___|_|  |_|  \___/|_____|_| |_|_| \_\

";

/// The project's public repository.
const PROJECT_URL: &str = "https://github.com/FerroHEALTH/FerroEHR";

/// The state of the deployment the banner reports beside the build.
#[derive(Debug, Clone, Copy)]
pub struct Posture<'a> {
    /// The ACTIVE generation set.
    pub profile: crate::config::profile::SpecProfile,
    /// The declared deployment posture and its open gaps.
    pub deployment: &'a crate::config::deployment::DeploymentPosture,
    /// One line per outbound TLS table that trusts roots with no revocation
    /// check ([`crate::outbound::unchecked_roots`]).
    pub unchecked_roots: &'a [String],
}

/// Renders the banner of `build` for `posture`, or `None` when the console
/// does not render `pretty`.
#[must_use]
pub fn render(
    build: &BuildInfo,
    posture: Posture<'_>,
    support: &str,
    rendering: Rendering,
    colour: bool,
) -> Option<String> {
    let Posture {
        profile,
        deployment,
        unchecked_roots,
    } = posture;
    let facts = [
        (
            "Product",
            "openEHR-conformant Clinical Data Repository".to_owned(),
        ),
        ("Maintainer", format!("Ruben Talstra · {PROJECT_URL}")),
        (
            "Manufacturer",
            format!("{} · {}", MANUFACTURER.name, MANUFACTURER.website),
        ),
        (
            "Contact",
            format!("{} · {}", MANUFACTURER.postal_address, MANUFACTURER.email),
        ),
        ("Profile", profile.as_str().to_owned()),
        (
            "openEHR RM",
            crate::telemetry::provenance::rm_for(profile).to_owned(),
        ),
        (
            "ITS-REST",
            crate::telemetry::provenance::ITS_REST.to_owned(),
        ),
        ("AQL", crate::telemetry::provenance::AQL.to_owned()),
        (
            "PostgreSQL",
            crate::telemetry::provenance::PG_TARGET.to_owned(),
        ),
        ("Support", support.to_owned()),
        ("Deployment", deployment.profile.to_string()),
    ];
    let mut out = banner(build, WORDMARK, &facts, rendering)?;
    if !unchecked_roots.is_empty() {
        let _ = writeln!(out);
        let _ = writeln!(out, "  TLS roots trusted with no revocation check:");
        for roots in unchecked_roots {
            for (index, line) in wrap(roots, 86).iter().enumerate() {
                let bullet = if index == 0 { "-" } else { " " };
                let _ = writeln!(out, "  {bullet} {line}");
            }
        }
    }
    // The sandbox notice: red where a terminal shows colour, and the same
    // words where it does not, because colour is the first thing a scraped
    // log loses (#3226).
    if deployment.profile == crate::config::deployment::DeploymentProfile::Sandbox {
        let (on, off) = if colour {
            ("\x1b[1;31m", "\x1b[0m")
        } else {
            ("", "")
        };
        let _ = writeln!(out);
        for line in wrap(
            "SANDBOX: this deployment has not made the production separations and must not hold \
             real patient data.",
            88,
        ) {
            let _ = writeln!(out, "{on}  {line}{off}");
        }
        for gap in &deployment.gaps {
            let _ = writeln!(out, "{on}  - {gap}{off}");
            for line in wrap(gap.describe(), 88) {
                let _ = writeln!(out, "{on}      {line}{off}");
            }
        }
    }
    Some(out)
}

/// Greedy word wrap at `width` columns, for the banner's fixed-width lines.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        if !current.is_empty() && current.len() + 1 + word.len() > width {
            lines.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(word);
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

/// Prints the banner of `build` to stdout when the console renders `pretty`.
/// Called from the binary before telemetry/log initialisation so the
/// structured formatter never mangles the art.
#[expect(
    clippy::print_stdout,
    reason = "the boot banner IS console output, and it prints before any \
              tracing subscriber exists"
)]
pub fn print(build: &BuildInfo, posture: Posture<'_>, rendering: Rendering) {
    let support = crate::support::SupportPeriod::current().describe_on(crate::support::today_utc());
    if let Some(text) = render(build, posture, &support, rendering, true) {
        println!("{text}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::deployment::{DeploymentGap, DeploymentPosture, DeploymentProfile};

    const SUPPORT: &str = "newest release only; fixes published until the end of October 2031";

    fn sandbox() -> DeploymentPosture {
        DeploymentPosture {
            profile: DeploymentProfile::Sandbox,
            gaps: vec![DeploymentGap::SharedCredential],
            accepted: Vec::new(),
            unverified_databases: Vec::new(),
        }
    }

    fn build(version: &'static str) -> BuildInfo {
        BuildInfo::new("ferroehr", version).with_commit("0123456789ab")
    }

    fn rendered(
        version: &'static str,
        profile: crate::config::profile::SpecProfile,
        deployment: &DeploymentPosture,
        colour: bool,
    ) -> String {
        render(
            &build(version),
            Posture {
                profile,
                deployment,
                unchecked_roots: &[],
            },
            SUPPORT,
            Rendering::Pretty,
            colour,
        )
        .expect("a pretty console prints the banner")
    }

    /// Only a `pretty` console prints the banner: a JSON log keeps its first
    /// byte for the collector.
    #[test]
    fn only_a_pretty_console_prints_the_banner() {
        assert!(
            render(
                &build("1.0.0"),
                Posture {
                    profile: crate::config::profile::SpecProfile::Development,
                    deployment: &sandbox(),
                    unchecked_roots: &[],
                },
                SUPPORT,
                Rendering::Json,
                false,
            )
            .is_none()
        );
    }

    /// The sandbox notice names the rule and every open gap, with or without
    /// colour; a production banner carries neither.
    #[test]
    fn the_sandbox_notice_survives_without_colour() {
        let development = crate::config::profile::SpecProfile::Development;
        let plain = rendered("1.0.0", development, &sandbox(), false);
        // The notice is wrapped to the banner's width, so compare on words.
        let words = plain.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(words.contains("must not hold real patient data"), "{plain}");
        assert!(plain.contains("shared_credential"), "{plain}");
        assert!(!plain.contains("\x1b["), "no escape codes without colour");
        let coloured = rendered("1.0.0", development, &sandbox(), true);
        assert!(coloured.contains("\x1b[1;31m"), "{coloured}");
        let production = DeploymentPosture {
            profile: DeploymentProfile::Production,
            gaps: Vec::new(),
            accepted: Vec::new(),
            unverified_databases: Vec::new(),
        };
        let quiet = rendered("1.0.0", development, &production, true);
        assert!(
            quiet.contains("production") && !quiet.contains("SANDBOX"),
            "{quiet}"
        );
    }

    #[test]
    fn banner_contains_version_maintainer_and_url() {
        let b = rendered(
            "9.9.9",
            crate::config::profile::SpecProfile::Development,
            &sandbox(),
            false,
        );
        assert!(b.contains("ferroehr 9.9.9 (0123456)"), "{b}");
        assert!(b.contains("Ruben Talstra"), "maintainer credit must appear");
        assert!(
            b.contains("https://github.com/FerroHEALTH/FerroEHR"),
            "project URL must appear"
        );
        assert!(b.contains("Profile"));
        assert!(b.contains("development"));
        assert!(b.contains("openEHR RM"));
        assert!(b.contains("PostgreSQL"));
    }

    /// The banner names the manufacturer with its postal address, its single
    /// point of contact and its website (Regulation (EU) 2025/327,
    /// `docs/law/eu/ehds/text.html` Art. 30(1)(g)).
    #[test]
    fn banner_names_the_manufacturer() {
        let b = rendered(
            "9.9.9",
            crate::config::profile::SpecProfile::Development,
            &sandbox(),
            false,
        );
        assert!(
            b.contains("Cadasto B.V. · https://www.cadasto.com/contact/\n"),
            "{b}"
        );
        assert!(
            b.contains("Comeniusstraat 2d, 1817 MS Alkmaar, The Netherlands · info@cadasto.com\n"),
            "{b}"
        );
    }

    /// The banner reports the ACTIVE generation, not a fixed pin: the stable
    /// profile prints the released RM version.
    #[test]
    fn banner_follows_the_active_profile() {
        let b = rendered(
            "9.9.9",
            crate::config::profile::SpecProfile::Stable,
            &sandbox(),
            false,
        );
        assert!(b.contains("stable"));
        assert!(b.contains("1.1.0"), "stable profile serves RM 1.1.0");
    }

    #[test]
    fn banner_lines_are_within_100_chars() {
        let support =
            crate::support::SupportPeriod::current().describe_on(crate::support::today_utc());
        let text = render(
            &crate::telemetry::build_info::build(),
            Posture {
                profile: crate::config::profile::SpecProfile::default(),
                deployment: &sandbox(),
                unchecked_roots: &[],
            },
            &support,
            Rendering::Pretty,
            false,
        )
        .expect("a pretty console prints the banner");
        for line in text.lines() {
            assert!(
                line.chars().count() <= 100,
                "banner line exceeds 100 chars ({}): {line:?}",
                line.chars().count()
            );
        }
    }

    #[test]
    fn banner_uses_real_package_version() {
        let text = render(
            &crate::telemetry::build_info::build(),
            Posture {
                profile: crate::config::profile::SpecProfile::default(),
                deployment: &sandbox(),
                unchecked_roots: &[],
            },
            SUPPORT,
            Rendering::Pretty,
            false,
        )
        .expect("a pretty console prints the banner");
        assert!(text.contains(env!("CARGO_PKG_VERSION")));
    }

    /// The banner states the support period's end month (CRA Art. 13(19)).
    #[test]
    fn banner_states_the_support_period() {
        let b = rendered(
            "9.9.9",
            crate::config::profile::SpecProfile::Development,
            &sandbox(),
            false,
        );
        assert!(b.contains(&format!("  Support       {SUPPORT}\n")), "{b}");
    }

    /// The banner names the roots an outbound TLS table trusts with no
    /// revocation check, wrapped to the banner's width.
    #[test]
    fn banner_names_the_roots_trusted_with_no_revocation_check() {
        let roots = format!(
            "audit.syslog.tls: no revocation check for CN={}",
            "Private Audit Root ".repeat(6)
        );
        let text = render(
            &build("9.9.9"),
            Posture {
                profile: crate::config::profile::SpecProfile::Development,
                deployment: &sandbox(),
                unchecked_roots: std::slice::from_ref(&roots),
            },
            SUPPORT,
            Rendering::Pretty,
            false,
        )
        .expect("a pretty console prints the banner");
        assert!(
            text.contains("TLS roots trusted with no revocation check"),
            "{text}"
        );
        assert!(
            text.contains("  - audit.syslog.tls: no revocation check for"),
            "{text}"
        );
        assert!(
            text.lines().all(|line| line.chars().count() <= 100),
            "{text}"
        );
        let quiet = rendered(
            "9.9.9",
            crate::config::profile::SpecProfile::Development,
            &sandbox(),
            false,
        );
        assert!(!quiet.contains("revocation"), "{quiet}");
    }
}
