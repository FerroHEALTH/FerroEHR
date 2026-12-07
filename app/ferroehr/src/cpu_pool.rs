// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! CPU-heavy work on a request's path, run on tokio's blocking pool under a
//! bound sized to the cores, so it never holds an async worker.
//!
//! A worker that polls one task for tens of milliseconds holds back every
//! task queued on it: one 32 MiB `DV_MULTIMEDIA` (about 43 MiB of JSON) in a
//! commit or an expanded read raised the latency of the small requests beside
//! it (#7225). The decode of such a body, the offload's digest of its blobs
//! and the encode of an expanded answer run here instead. At most as many of
//! them run at once as the host has cores, so they compete with the workers
//! for no more than that; the rest wait for a permit without holding a
//! worker. No openEHR spec governs runtime scheduling: our own design.

use std::num::NonZeroUsize;
use std::sync::LazyLock;

use tokio::sync::Semaphore;
use tokio::task::JoinError;

/// The size of a request body, or of the text of an answer, at which its
/// decode or encode runs here.
///
/// A JSON decode or encode of 1 MiB runs for milliseconds, past tokio's 10 to
/// 100 µs between await points
/// (<https://docs.rs/tokio/latest/tokio/task/fn.spawn_blocking.html>). No
/// spec governs this: our own estimate.
pub const LARGE_BODY_BYTES: usize = 1024 * 1024;

/// The permits of the pool: one per core.
static PERMITS: LazyLock<Semaphore> = LazyLock::new(|| {
    Semaphore::new(std::thread::available_parallelism().map_or(1, NonZeroUsize::get))
});

/// Why work sent to the pool returned no answer.
#[derive(Debug, thiserror::Error)]
pub enum CpuPoolError {
    /// The runtime shut down before the work ran to its end.
    #[error("the runtime shut down before the CPU-bound work finished")]
    ShutDown(#[source] JoinError),
}

/// Runs `work` on the blocking pool once one of the pool's permits is free,
/// and returns its answer. A panic in `work` resumes on the caller, as if
/// the work had run inline.
///
/// # Errors
/// [`CpuPoolError::ShutDown`] when the runtime shuts down first.
pub async fn run<T, F>(work: F) -> Result<T, CpuPoolError>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    // NOTE: our own design, the semaphore is never closed, so an acquire that fails is a
    // closed pool, which runs the work without a bound rather than refusing the request.
    let _permit = PERMITS.acquire().await.ok();
    match tokio::task::spawn_blocking(work).await {
        Ok(answer) => Ok(answer),
        Err(failed) if failed.is_panic() => std::panic::resume_unwind(failed.into_panic()),
        Err(failed) => Err(CpuPoolError::ShutDown(failed)),
    }
}

/// The probe the isolation tests measure with: how long a small request
/// waits while a large job runs beside it on the same runtime.
#[cfg(any(test, feature = "test-probe"))]
pub mod probe {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    /// The longest a small task waited past its 1 ms sleep while `large` ran
    /// beside it on the same runtime, and how long `large` took.
    ///
    /// # Errors
    /// The [`tokio::task::JoinError`] of a task that did not finish, a panic of
    /// `large` included.
    pub async fn small_delay_beside<F>(
        large: F,
    ) -> Result<(Duration, Duration), tokio::task::JoinError>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let stop = Arc::new(AtomicBool::new(false));
        let ticker = tokio::spawn({
            let stop = Arc::clone(&stop);
            async move {
                let mut worst = Duration::ZERO;
                while !stop.load(Ordering::Relaxed) {
                    let asked = Instant::now();
                    tokio::time::sleep(Duration::from_millis(1)).await;
                    worst = worst.max(asked.elapsed().saturating_sub(Duration::from_millis(1)));
                }
                worst
            }
        });
        // Let the small task take its first turn before the large job starts.
        tokio::time::sleep(Duration::from_millis(5)).await;
        let started = Instant::now();
        // The large job is a task of its own, so it shares the runtime's workers with
        // the small one, as a request does; the test's own body runs on no worker.
        tokio::spawn(large).await?;
        let took = started.elapsed();
        stop.store(true, Ordering::Relaxed);
        Ok((ticker.await?, took))
    }

    /// The body of a large commit: the corpus e-referral example as JSON.
    ///
    /// Its `DV_MULTIMEDIA` carries `bytes` bytes inline. The bytes come from a fixed sequence, so a test is
    /// repeatable.
    ///
    /// # Panics
    /// When the corpus example is missing or holds no `DV_MULTIMEDIA` where
    /// it should: the fixture itself is broken.
    #[must_use]
    #[expect(
        clippy::disallowed_types,
        clippy::expect_used,
        reason = "a test fixture: the corpus example is edited as the JSON it is, and a missing \
                  example is a broken fixture the test should stop on"
    )]
    pub fn ereferral_with_blob(bytes: usize) -> String {
        use base64::Engine as _;
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/templates/ckm/ereferral.example.json"
        );
        let text = std::fs::read_to_string(path).expect("the corpus example should be there");
        let mut example: serde_json::Value =
            serde_json::from_str(&text).expect("the corpus example should be JSON");
        let media = example
            .pointer_mut("/content/3/items/0/data/events/0/data/items/5/value")
            .expect("the example should hold its DV_MULTIMEDIA there");
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        let data: Vec<u8> = (0..bytes)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state.to_le_bytes()[0]
            })
            .collect();
        // The example's own DV_MULTIMEDIA, made inline: its `uri` gives way to the bytes.
        let media = media
            .as_object_mut()
            .expect("the example's DV_MULTIMEDIA should be an object");
        media.remove("uri");
        media.insert("size".to_owned(), bytes.into());
        media.insert(
            "data".to_owned(),
            base64::engine::general_purpose::STANDARD
                .encode(data)
                .into(),
        );
        example.to_string()
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::probe::small_delay_beside;
    use super::run;

    /// Busy work that holds a thread for `length`, as a large decode does.
    fn spin(length: Duration) -> u64 {
        let started = Instant::now();
        let mut turns: u64 = 0;
        while started.elapsed() < length {
            turns = turns.wrapping_add(1);
            std::hint::black_box(turns);
        }
        turns
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn work_on_the_pool_leaves_the_one_worker_to_the_small_requests() {
        let (delay, took) = small_delay_beside(async {
            run(|| spin(Duration::from_millis(400)))
                .await
                .expect("the pool should answer");
        })
        .await
        .expect("the probe should finish");
        assert!(
            took >= Duration::from_millis(400),
            "the work ran for {took:?}"
        );
        assert!(
            delay * 4 < took,
            "a small request waited {delay:?} while the work ran for {took:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn the_same_work_inline_holds_the_small_requests_for_its_whole_length() {
        // The control: without the pool, the one worker is held and the small
        // request waits for the whole of the work.
        let (delay, took) = small_delay_beside(async {
            tokio::task::yield_now().await;
            spin(Duration::from_millis(400));
        })
        .await
        .expect("the probe should finish");
        assert!(
            delay * 2 > took,
            "the inline work should have held the worker: a small request waited {delay:?} of {took:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_panic_on_the_pool_resumes_on_the_caller() {
        let failed =
            tokio::spawn(async { run(|| -> u8 { panic!("the work should panic") }).await }).await;
        assert!(failed.is_err_and(|e| e.is_panic()));
    }
}
