//! Scratch probe for #5906 (not committed).
use std::time::{Duration, Instant};

use axum::body::Body;
use http::{Request, header};

use crate::common::{self, BASE};

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn probe_burst_of_ehr_creates() {
    let (_db, pool, app, _ehr) = common::audited_app("subject-x", "admin").await;
    let sampler = {
        let pool = pool.clone();
        tokio::spawn(async move {
            let mut out = Vec::new();
            for _ in 0..120 {
                let rows: Vec<(Option<String>, Option<String>, Option<String>, Option<f64>, String)> = sqlx::query_as(
                    "SELECT state, wait_event_type, wait_event, extract(epoch FROM now() - xact_start)::float8, left(regexp_replace(query, '\\s+', ' ', 'g'), 110) \
                     FROM pg_stat_activity WHERE datname = current_database() AND pid <> pg_backend_pid() AND backend_type = 'client backend' \
                     AND (state <> 'idle')").fetch_all(&pool).await.unwrap_or_default();
                for r in &rows { if r.3.unwrap_or(0.0) > 1.0 { eprintln!("ACT {:?}", r); } }
                out.push(rows);
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            out
        })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut tasks = Vec::new();
    for _ in 0..20 {
        let app = app.clone();
        tasks.push(tokio::spawn(async move {
            let started = Instant::now();
            let req = Request::post(format!("{BASE}/ehr"))
                .header(header::AUTHORIZATION, common::basic_credential("admin"))
                .body(Body::empty())
                .unwrap();
            let (status, _) = common::send_body(&app, req).await;
            (status, started.elapsed())
        }));
    }
    for t in tasks {
        let (s, e) = t.await.unwrap();
        eprintln!("REQ {s} {e:?}");
    }
    sampler.abort();
    drop(sampler.await);
}
