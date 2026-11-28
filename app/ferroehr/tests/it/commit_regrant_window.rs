// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The startup `WARN` of a deployment whose party and clinical domains are
//! separate databases (#6854): there a commit's decision on the party copies
//! is not re-checked at its commit statement, and the server says so. No
//! openEHR spec governs the copies: our own design.

use std::sync::Arc;

use ferroehr::db::domain::DomainPools;
use ferroehr::service::FerroEhrService;

/// A `tracing` writer that collects everything the run emits into one buffer.
#[derive(Clone, Default)]
struct Captured(Arc<std::sync::Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().expect("the trace buffer lock")).into_owned()
    }
}

impl std::io::Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .expect("the trace buffer lock")
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Captured {
    type Writer = Self;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// Whether `svc` says the window, and what it emitted.
async fn warned(svc: &FerroEhrService) -> (bool, String) {
    let captured = Captured::default();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::WARN)
        .with_writer(captured.clone())
        .finish();
    let open = {
        let _guard = tracing::subscriber::set_default(subscriber);
        svc.warn_commit_regrant_window()
            .await
            .expect("the pools answer")
    };
    (open, captured.text())
}

/// Party and clinical domains in separate databases: the door is closed and
/// the server warns, naming the window.
#[tokio::test]
async fn separate_party_and_clinical_databases_warn_of_the_window() {
    let clinical = testkit::db().await.expect("testkit database");
    let party = testkit::db().await.expect("testkit database");
    let svc = FerroEhrService::new(&DomainPools {
        clinical: clinical.pool(),
        party: party.pool(),
        audit: clinical.pool(),
    });
    let (open, text) = warned(&svc).await;
    assert!(!open, "the door is closed across two databases");
    assert!(
        text.contains("WARN") && text.contains("6854") && text.contains("does not refuse it"),
        "the server warns of the window: {text}"
    );
}

/// One database for both domains: the door is open and the server says
/// nothing of a window.
#[tokio::test]
async fn one_database_for_both_domains_warns_of_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let svc = FerroEhrService::new(&DomainPools::from_shared(&db.pool()));
    let (open, text) = warned(&svc).await;
    assert!(open, "the door is open in one database");
    assert!(!text.contains("6854"), "no window is warned of: {text}");
}
