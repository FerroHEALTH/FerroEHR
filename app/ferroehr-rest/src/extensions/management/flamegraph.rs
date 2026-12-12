// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The on-demand CPU flamegraph body: pprof sampling + inferno SVG render.
//!
//! NOTE: no openEHR spec governs this — our own operational surface (the
//! `/management` extension). The profiler is the `pprof` crate's `SIGPROF`
//! sampler (<https://docs.rs/pprof/latest/pprof/>): one guard samples the
//! whole process for the requested window, then the report renders straight
//! to a flamegraph SVG. Exactly one sample window may run at a time — the
//! profiler is process-global state, so a second concurrent request is a
//! `409`, never a queued wait (an operator retries in seconds; a silent queue
//! would stack sample windows end-to-end and hold request slots).

use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use tokio::sync::Mutex;

use ferroehr::config::management::ProfilingConfig;
use openehr_its::rest::runtime::ApiError;

/// The one process-wide profiling permit.
#[derive(Debug, Clone, Default)]
pub struct ProfilerSlot(Arc<Mutex<()>>);

impl ProfilerSlot {
    /// Take the permit, or `Err` when a sample window is already running.
    fn try_acquire(&self) -> Result<tokio::sync::OwnedMutexGuard<()>, ApiError> {
        Arc::clone(&self.0).try_lock_owned().map_err(|_busy| {
            ApiError::Conflict(
                "a profiling sample window is already running; retry when it completes".to_owned(),
            )
        })
    }
}

/// Query parameters of `GET /management/flamegraph`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FlamegraphParams {
    /// The sample window in seconds (default 10, capped by
    /// `management.profiling.max_duration` and the request timeout).
    pub seconds: Option<u16>,
    /// The sampling frequency in Hz (default 99, capped by
    /// `management.profiling.max_frequency`).
    pub frequency: Option<i32>,
}

/// The time a sample takes past its window: building the report, resolving
/// its frames and rendering the SVG.
///
/// Resolving the frames of a 12 s window at 499 Hz against the image's
/// debug file took 10 to 12 s under load (#7569).
pub const RENDER_ALLOWANCE: Duration = Duration::from_secs(20);

/// The request timeout of a listener that serves the management surface on
/// its own: the server's, raised so the longest configured window and its
/// render fit.
#[must_use]
pub fn own_listener_timeout(
    server: ferrohealth_config::units::Duration,
    profiling: ProfilingConfig,
) -> ferrohealth_config::units::Duration {
    let render = u64::try_from(RENDER_ALLOWANCE.as_millis()).unwrap_or(u64::MAX);
    let needed = profiling.max_duration.as_millis().saturating_add(render);
    ferrohealth_config::units::Duration::from_millis(server.as_millis().max(needed))
}

/// The bounds one sample request is held to: the configured caps, and the
/// longest window the serving listener's request timeout leaves room for.
#[derive(Debug, Clone, Copy)]
pub struct SampleLimits {
    profiling: ProfilingConfig,
    request_timeout: Duration,
}

impl SampleLimits {
    /// The caps of `profiling` on a listener whose requests time out after
    /// `request_timeout`.
    #[must_use]
    pub const fn new(profiling: ProfilingConfig, request_timeout: Duration) -> Self {
        Self {
            profiling,
            request_timeout,
        }
    }

    /// The longest window a request is served: the configured cap, or less
    /// when the request timeout leaves less beside the render.
    #[must_use]
    pub fn longest_window(&self) -> u16 {
        let fits = self
            .request_timeout
            .saturating_sub(RENDER_ALLOWANCE)
            .as_secs();
        u16::try_from(fits)
            .unwrap_or(u16::MAX)
            .min(self.profiling.max_seconds())
    }
}

/// The validated sample request: window + frequency, both inside the
/// configured caps.
#[derive(Debug, Clone, Copy)]
struct SamplePlan {
    seconds: u16,
    frequency: i32,
}

/// Validate `params` against `limits`. A request beyond a cap is a `400`
/// naming the cap, never silently clamped (the caller must know what was
/// actually sampled).
fn plan(params: &FlamegraphParams, limits: SampleLimits) -> Result<SamplePlan, ApiError> {
    let longest = limits.longest_window();
    let seconds = params.seconds.unwrap_or_else(|| 10.min(longest));
    if seconds == 0 || seconds > longest {
        let bound = if longest < limits.profiling.max_seconds() {
            format!(
                "the request timeout of {} s (server.request_timeout) less {} s to render; \
                 serve the management surface on its own listener (management.listen) \
                 for the full management.profiling.max_duration",
                limits.request_timeout.as_secs(),
                RENDER_ALLOWANCE.as_secs()
            )
        } else {
            "management.profiling.max_duration".to_owned()
        };
        return Err(ApiError::BadRequest(format!(
            "seconds must be between 1 and {longest} ({bound})"
        )));
    }
    let max_frequency = limits.profiling.max_frequency;
    let frequency = params.frequency.unwrap_or_else(|| 99.min(max_frequency));
    if frequency < 1 || frequency > max_frequency {
        return Err(ApiError::BadRequest(format!(
            "frequency must be between 1 and {max_frequency} Hz (management.profiling.max_frequency)"
        )));
    }
    Ok(SamplePlan { seconds, frequency })
}

/// Sample the process for the requested window and render the flamegraph SVG.
///
/// The whole session — start the guard, sit out the window, build the report,
/// render — runs on one blocking-pool thread (`spawn_blocking`): the pprof
/// guard is not `Send`, and parking a blocking thread for a bounded,
/// operator-triggered window is the intended use of the blocking pool
/// (<https://docs.rs/tokio/latest/tokio/task/fn.spawn_blocking.html>).
///
/// # Errors
///
/// * [`ApiError::BadRequest`] — a parameter outside `limits`.
/// * [`ApiError::Conflict`] — a sample window is already running.
/// * [`ApiError::Internal`] — the profiler failed to start, sample, or render;
///   the diagnostic goes to the trace record, the body stays curated.
pub async fn sample_flamegraph_svg(
    slot: &ProfilerSlot,
    limits: SampleLimits,
    params: &FlamegraphParams,
) -> Result<Vec<u8>, ApiError> {
    let plan = plan(params, limits)?;
    let permit = slot.try_acquire()?;
    tracing::info!(
        seconds = plan.seconds,
        frequency = plan.frequency,
        "profiling: CPU sample window started"
    );
    let rendered = tokio::task::spawn_blocking(move || {
        // The permit lives on the blocking thread for the whole session, so a
        // concurrent request conflicts for exactly as long as sampling runs.
        let held_permit = permit;
        let svg = run_sample(plan);
        drop(held_permit);
        svg
    })
    .await;
    match rendered {
        Ok(Ok(svg)) => Ok(svg),
        Ok(Err(error)) => {
            tracing::warn!(%error, "profiling: sample window failed");
            Err(ApiError::Internal("profiling failed".to_owned()))
        }
        Err(join_error) => {
            tracing::warn!(%join_error, "profiling: sampling task did not complete");
            Err(ApiError::Internal("profiling failed".to_owned()))
        }
    }
}

/// The collapsed-stack lines pprof's own `flamegraph` feature folds a report
/// into (`thread;outer;…;leaf count`), reproduced from pprof 0.15's
/// `Report::flamegraph_with_options` over the report's public fields.
///
/// NOTE: #2406 — pprof's `flamegraph` feature pins `inferno ^0.11` (quick-xml
/// 0.26, RUSTSEC-2026-0194/0195); folding here and rendering through the
/// direct `inferno` 0.12 dependency keeps that pair out of the graph.
fn folded_lines(report: &pprof::Report) -> Vec<String> {
    report
        .data
        .iter()
        .map(|(frames, count)| {
            let mut segments = vec![frames.thread_name_or_id()];
            for frame in frames.frames.iter().rev() {
                for symbol in frame.iter().rev() {
                    segments.push(symbol.to_string());
                }
            }
            format!("{} {count}", segments.join(";"))
        })
        .collect()
}

/// The synchronous profiling session: guard → sleep out the window → report →
/// SVG bytes. Runs entirely on one blocking-pool thread.
fn run_sample(plan: SamplePlan) -> Result<Vec<u8>, Box<dyn std::error::Error + Send + Sync>> {
    let guard = pprof::ProfilerGuardBuilder::default()
        .frequency(plan.frequency)
        // pprof walks the frame-pointer chain (its `frame-pointer` feature,
        // #5723), so a sample anywhere in our own code is safe to unwind; a
        // sample inside these libraries, which may be compiled without frame
        // pointers or interrupted holding their locks, is dropped.
        .blocklist(&["libc", "libgcc", "pthread", "vdso"])
        .build()?;
    std::thread::sleep(Duration::from_secs(u64::from(plan.seconds)));
    let report = guard.report().build()?;
    let mut svg = Vec::new();
    let lines = folded_lines(&report);
    if !lines.is_empty() {
        inferno::flamegraph::from_lines(
            &mut inferno::flamegraph::Options::default(),
            lines.iter().map(String::as_str),
            &mut svg,
        )?;
    }
    // A window that caught ZERO samples (an idle process) renders nothing —
    // pprof/inferno write no bytes for an empty frame set. Serving 0 bytes as
    // `image/svg+xml` would be a lie; answer with a well-formed SVG that says
    // what happened instead. (Our own operational surface — no openEHR spec
    // governs this.)
    if svg.is_empty() {
        svg.extend_from_slice(
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="600" height="40"><text x="10" y="25" font-family="monospace">no samples captured in the window (process idle)</text></svg>"#,
        );
    }
    Ok(svg)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default caps on a listener with the default 30 s request timeout
    /// of its own.
    fn limits() -> SampleLimits {
        let profiling = ProfilingConfig::default();
        let own = own_listener_timeout(
            ferrohealth_config::units::Duration::from_secs(30),
            profiling,
        );
        SampleLimits::new(profiling, own.get())
    }

    #[test]
    fn defaults_fit_inside_caps() {
        let p = plan(&FlamegraphParams::default(), limits()).expect("defaults must plan");
        assert_eq!(p.seconds, 10);
        assert_eq!(p.frequency, 99);
    }

    #[test]
    fn defaults_shrink_to_a_tighter_cap() {
        let tight = ProfilingConfig {
            max_duration: ferrohealth_config::units::Duration::from_secs(5),
            max_frequency: 50,
        };
        let p = plan(
            &FlamegraphParams::default(),
            SampleLimits::new(tight, Duration::from_secs(30)),
        )
        .expect("defaults must plan");
        assert_eq!(p.seconds, 5);
        assert_eq!(p.frequency, 50);
    }

    #[test]
    fn over_cap_is_refused_not_clamped() {
        let over_seconds = FlamegraphParams {
            seconds: Some(31),
            frequency: None,
        };
        assert!(matches!(
            plan(&over_seconds, limits()),
            Err(ApiError::BadRequest(_))
        ));
        let over_frequency = FlamegraphParams {
            seconds: None,
            frequency: Some(1000),
        };
        assert!(matches!(
            plan(&over_frequency, limits()),
            Err(ApiError::BadRequest(_))
        ));
    }

    #[test]
    fn zero_and_negative_are_refused() {
        let zero_seconds = FlamegraphParams {
            seconds: Some(0),
            frequency: None,
        };
        assert!(matches!(
            plan(&zero_seconds, limits()),
            Err(ApiError::BadRequest(_))
        ));
        let negative_frequency = FlamegraphParams {
            seconds: None,
            frequency: Some(-1),
        };
        assert!(matches!(
            plan(&negative_frequency, limits()),
            Err(ApiError::BadRequest(_))
        ));
    }

    #[test]
    fn an_own_listener_serves_the_longest_configured_window_and_its_render() {
        let profiling = ProfilingConfig::default();
        let server = ferrohealth_config::units::Duration::from_secs(30);
        let own = own_listener_timeout(server, profiling);
        assert_eq!(50, own.as_secs(), "30 s of window and 20 s to render");
        assert_eq!(30, SampleLimits::new(profiling, own.get()).longest_window());
        let longer = ferrohealth_config::units::Duration::from_secs(60);
        assert_eq!(
            60,
            own_listener_timeout(longer, profiling).as_secs(),
            "a longer server timeout is kept"
        );
        let full = FlamegraphParams {
            seconds: Some(30),
            frequency: None,
        };
        assert_eq!(
            30,
            plan(&full, limits())
                .expect("the full window plans")
                .seconds
        );
    }

    #[test]
    fn on_the_shared_listener_a_window_past_the_request_timeout_is_refused() {
        let shared = SampleLimits::new(ProfilingConfig::default(), Duration::from_secs(30));
        assert_eq!(10, shared.longest_window());
        let full = FlamegraphParams {
            seconds: Some(30),
            frequency: None,
        };
        let Err(ApiError::BadRequest(detail)) = plan(&full, shared) else {
            panic!("a 30 s window under a 30 s request timeout must be refused");
        };
        assert!(detail.contains("between 1 and 10"), "{detail}");
        assert!(detail.contains("server.request_timeout"), "{detail}");
        assert!(detail.contains("management.listen"), "{detail}");
        let none_fits = SampleLimits::new(ProfilingConfig::default(), Duration::from_secs(5));
        assert_eq!(0, none_fits.longest_window());
        assert!(matches!(
            plan(&FlamegraphParams::default(), none_fits),
            Err(ApiError::BadRequest(_))
        ));
    }

    #[test]
    fn second_acquire_conflicts_while_held() {
        let slot = ProfilerSlot::default();
        let held = slot.try_acquire().expect("first acquire");
        assert!(matches!(slot.try_acquire(), Err(ApiError::Conflict(_))));
        drop(held);
        assert!(slot.try_acquire().is_ok());
    }
}
