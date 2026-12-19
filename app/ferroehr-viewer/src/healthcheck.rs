// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferroehr-viewer healthcheck`: the image's probe.
//!
//! The base has no shell and no HTTP client, so the binary asks its own
//! `GET /up` over loopback, on the port `SERVER_PORT` names, and exits 0 on
//! a 200. It reads neither the viewer's file nor the provider, so a probe
//! costs one local request.

use std::process::ExitCode;
use std::time::Duration;

use laravel::config::Env;

/// Laravel for Rust's listening port when `SERVER_PORT` names none.
const DEFAULT_PORT: u16 = 8000;

/// Asks `GET /up` on loopback and answers 0 on a 200, 1 otherwise.
pub fn probe() -> ExitCode {
    let port = Env::from_process()
        .get::<u16>("SERVER_PORT")
        .unwrap_or(DEFAULT_PORT);
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return ExitCode::FAILURE;
    };
    let up = runtime.block_on(async move {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .ok()?;
        let answer = client
            .get(format!("http://127.0.0.1:{port}/up"))
            .send()
            .await
            .ok()?;
        Some(answer.status() == http::StatusCode::OK)
    });
    if up == Some(true) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
