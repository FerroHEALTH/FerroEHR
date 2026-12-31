// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The file work of a journal, on a thread of its own and never for longer than its
//! directory answers.
//!
//! A call on a network volume that is gone does not return, and nothing can end it. So
//! no thread of the runtime makes one: whoever waits gives the work up, and the thread
//! ends at its next call once the volume is back. While it hangs no other is started.
//! No specification governs it: our own design (#8361).

use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use tokio::sync::{Mutex, oneshot};
use tokio::time::timeout;

use super::journal::JournalError;
use super::store::CopyError;

/// How often the one that waits looks whether the work goes on.
const LOOKED: Duration = Duration::from_secs(1);
/// After how many looks without a new call the work is given up, as
/// [`JournalError::Unanswered`] says. A long work whose calls return goes on.
const SILENT: u32 = 5;

/// Runs the file work of one journal, one piece at a time.
#[derive(Debug, Default)]
pub struct Disk {
    /// Held by the thread that works, to its end.
    turn: Arc<Mutex<()>>,
    /// The calls that were begun.
    calls: AtomicU64,
    /// Whether the work under way was given up.
    given_up: AtomicBool,
}

impl Disk {
    /// Runs `work` and waits for it as long as its calls return.
    ///
    /// # Errors
    /// Those of `work`; [`JournalError::Unanswered`] when a call does not return, and at
    /// once while an earlier one has not.
    pub async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> Result<T, JournalError> + Send + 'static,
    ) -> Result<T, CopyError> {
        let turn = Arc::clone(&self.turn);
        let turn = if self.given_up.load(Ordering::Acquire) {
            turn.try_lock_owned()
                .map_err(|_held| JournalError::Unanswered)?
        } else {
            self.heard(turn.lock_owned()).await?
        };
        self.given_up.store(false, Ordering::Release);
        let (answer, answered) = oneshot::channel();
        std::thread::Builder::new()
            .name("withdrawals".to_owned())
            .spawn(move || {
                let done = work();
                drop(turn);
                // NOTE: our own design, an answer nobody waits for any more is not needed.
                drop(answer.send(done));
            })
            .map_err(JournalError::Thread)?;
        Ok(self.heard(answered).await???)
    }

    /// Notes that the work makes a call.
    ///
    /// # Errors
    /// [`JournalError::Unanswered`] once it was given up: another process may have gone
    /// on in its place.
    pub(super) fn call(&self) -> Result<(), JournalError> {
        if self.given_up.load(Ordering::Acquire) {
            return Err(JournalError::Unanswered);
        }
        self.calls.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    /// Has the work under way end before its next call.
    pub(super) fn give_up(&self) {
        self.given_up.store(true, Ordering::Release);
    }

    /// Waits for `answer` while calls are made.
    async fn heard<T>(&self, answer: impl Future<Output = T>) -> Result<T, JournalError> {
        let mut answer = pin!(answer);
        let (mut calls, mut silent) = (self.calls.load(Ordering::Acquire), 0);
        while silent < SILENT {
            if let Ok(answer) = timeout(LOOKED, &mut answer).await {
                return Ok(answer);
            }
            let made = self.calls.load(Ordering::Acquire);
            silent = if made == calls { silent + 1 } else { 0 };
            calls = made;
        }
        self.give_up();
        Err(JournalError::Unanswered)
    }
}
