// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `ferroehr-viewer` binary: it reads the viewer's file, signs in at
//! the provider it names, and runs the Laravel for Rust app. Two jobs run
//! before any of that: `healthcheck`, the image's probe, and `config check`,
//! which checks the file and exits without reaching the provider.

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
        ["config", "check"] => {
            app::viewer::install_tls_provider();
            match app::config::Config::load().and_then(|config| config.resolve()) {
                Ok(_) => ExitCode::SUCCESS,
                Err(error) => report(&error),
            }
        }
        _ => match app::viewer::boot() {
            Ok(builder) => builder.run(),
            Err(error) => report(&error),
        },
    }
}

#[expect(
    clippy::print_stderr,
    reason = "a binary that cannot start says why on its standard error before any log runs"
)]
fn report(error: &app::config::error::Error) -> ExitCode {
    eprintln!("ferroehr-viewer: {error}");
    ExitCode::FAILURE
}
