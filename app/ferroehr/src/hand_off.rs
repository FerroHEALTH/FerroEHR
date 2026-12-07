// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! CPU-bound work on a request's path, run so that it does not stall the
//! other requests its worker thread holds.
//!
//! A tokio worker that polls one task for tens of milliseconds holds back
//! every task queued on it, so a single large body (a 32 MiB `DV_MULTIMEDIA`
//! is about 43 MiB of JSON) raised the p99 of every other request (#7225).
//! [`tokio::task::block_in_place`] hands the worker's queue to another thread
//! before the work runs, and keeps the work on the borrowed data it needs, so
//! nothing is copied across a task boundary. No openEHR spec governs runtime
//! scheduling: our own design.

/// The body or answer size at which its decode or encode hands its worker off.
///
/// A JSON decode or encode of 1 MiB
/// runs for milliseconds, well past tokio's 10 to 100 µs between await points
/// (<https://docs.rs/tokio/latest/tokio/task/fn.block_in_place.html>). No
/// spec governs this: our own estimate.
pub const LARGE_BODY_BYTES: usize = 1024 * 1024;

/// Runs `work`, relieving this worker of its other tasks first when `large`
/// says the work can hold it past tokio's budget.
///
/// [`tokio::task::block_in_place`] panics on a current-thread runtime, which
/// runs the work inline, as it does outside a runtime.
pub fn hand_off<T>(large: bool, work: impl FnOnce() -> T) -> T {
    if large
        && matches!(
            tokio::runtime::Handle::try_current().map(|h| h.runtime_flavor()),
            Ok(tokio::runtime::RuntimeFlavor::MultiThread)
        )
    {
        return tokio::task::block_in_place(work);
    }
    work()
}

#[cfg(test)]
mod tests {
    use super::hand_off;

    #[test]
    fn work_outside_a_runtime_runs_inline() {
        assert_eq!(hand_off(true, || 7), 7);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_current_thread_runtime_runs_the_work_inline() {
        assert_eq!(hand_off(true, || 7), 7);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_large_job_leaves_its_worker_and_returns_its_answer() {
        let words = ["a", "b"];
        assert_eq!(hand_off(true, || words.join("")), "ab");
        assert_eq!(hand_off(false, || words.len()), 2);
    }
}
