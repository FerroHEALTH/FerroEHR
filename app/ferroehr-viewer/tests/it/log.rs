// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The viewer's log names the route's template and never the path.
//!
//! Nor does it name the query or an id in either, whatever the answer and
//! whatever the filter.

use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use ferrohealth_telemetry::telemetry::{Console, Service, Telemetry};
use laravel::config::logging::Logging;
use laravel::testing::MakesHttpRequests as _;
use tracing_subscriber::layer::SubscriberExt as _;
use wiremock::matchers::method;
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer};

/// The invented EHR every address names.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The day every query names, invented.
const DAY: &str = "1987-04-13";

/// What the log wrote.
#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<u8>>>);

impl Lines {
    fn text(&self) -> String {
        let written = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&written).into_owned()
    }
}

impl io::Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The log at `level` in `format`, written to the lines it returns, for as
/// long as the guard lives.
fn log(format: &str, level: &str) -> (Lines, tracing::subscriber::DefaultGuard) {
    let logging: Logging = laravel::Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("LOG_FORMAT", format), ("LOG_LEVEL", level)])
        .create()
        .config()
        .logging
        .clone();
    let section = app::log::section(&logging).expect("the level is a filter");
    let lines = Lines::default();
    let written = lines.clone();
    let layers = Telemetry::new(&section, Service::new("viewer", "0.0.0"))
        .expect("the log builds")
        .layers(&section, &Console::new(false, None), move || {
            written.clone()
        })
        .expect("the layers build");
    let subscriber = tracing_subscriber::registry().with(layers.layers);
    (lines, tracing::subscriber::set_default(subscriber))
}

#[tokio::test]
async fn no_line_names_a_path_a_query_or_an_id_in_either() {
    for format in ["json", "text"] {
        for refusal in [None, Some(403), Some(500)] {
            let viewer = Viewer::start().await.expect("the viewer starts");
            let (session, _) = viewer.sign_in().await.expect("the user signs in");
            match refusal {
                None => viewer.serve_record().await.expect("the record's reads"),
                Some(status) => {
                    Mock::given(method("GET"))
                        .respond_with(ResponseTemplate::new(status))
                        .mount(&viewer.cdr)
                        .await;
                }
            }
            let (lines, _logging) = log(format, "trace");
            for path in [
                format!("/patients/{EHR}/care?at={DAY}"),
                format!("/nowhere/{EHR}?at={DAY}"),
            ] {
                viewer.app.get(&path).cookie(SESSION_COOKIE, &session).await;
            }
            // Signed out, the page is refused before it is read.
            viewer
                .app
                .get(format!("/patients/{EHR}/care?at={DAY}"))
                .await
                .assert_redirect_to("/sign-in");
            let text = lines.text();
            for named in [EHR, "7d2f9a1c", DAY] {
                assert!(!text.contains(named), "{format} {refusal:?}: {text}");
            }
            for written in ["/patients/{ehr_id}/care", "/{fallback}", "request_id"] {
                assert!(text.contains(written), "{format} {refusal:?}: {text}");
            }
        }
    }
}

#[test]
fn the_level_is_the_operators_and_the_frameworks_request_line_stays_off() {
    let (lines, _logging) = log("json", "laravel::request=trace,app=warn");
    tracing::error!(target: "laravel::request", "Qz7line");
    tracing::info!(target: "app::quiet", "Qz7quiet");
    tracing::warn!(target: "app::heard", "Qz7heard");
    let text = lines.text();
    assert!(
        !text.contains("Qz7line") && !text.contains("Qz7quiet"),
        "{text}"
    );
    assert!(text.contains("Qz7heard"), "{text}");
}
