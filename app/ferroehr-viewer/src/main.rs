// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `ferroehr-viewer` binary: it reads the viewer's file, signs in at
//! the provider it names, and runs the Laravel for Rust app. Three jobs run
//! before any of that: `healthcheck`, the image's probe, `config check`,
//! which checks the file and exits without reaching the provider, and
//! `--version`, which states this build.

use std::process::ExitCode;

fn main() -> ExitCode {
    let job: Vec<String> = std::env::args().skip(1).take(2).collect();
    match job
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["healthcheck"] => app::healthcheck::probe(),
        ["--version"] => version(),
        ["config", "check"] => {
            app::viewer::install_tls_provider();
            match app::config::Config::load().and_then(|config| config.resolve()) {
                Ok(_) => ExitCode::SUCCESS,
                Err(error) => report(&error),
            }
        }
        _ => match app::viewer::boot().and_then(app::viewer::run) {
            Ok(code) => code,
            Err(error) => report(&error),
        },
    }
}

#[expect(
    clippy::print_stdout,
    reason = "the version is what the command answers"
)]
fn version() -> ExitCode {
    println!("{}", app::about::BUILD.version_text());
    ExitCode::SUCCESS
}

#[expect(
    clippy::print_stderr,
    reason = "a binary that cannot start says why on its standard error before any log runs"
)]
fn report(error: &app::config::error::Error) -> ExitCode {
    // The cause chain, outermost first: no message prints its own source (RFC 0201).
    let mut parts = vec![error.to_string()];
    let mut cause = std::error::Error::source(error);
    while let Some(source) = cause {
        parts.push(source.to_string());
        cause = source.source();
    }
    eprintln!("ferroehr-viewer: {}", parts.join(": "));
    ExitCode::FAILURE
}
