//! Prometheus counters of the analysis workers (process-wide atomics), and the
//! rendering of those counters plus the job and segment gauges.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rpodder_core::types::{AnalysisStats, JobOrigin, JobStatus};

const ORIGINS: usize = JobOrigin::ALL.len();
/// Bytes downloaded, by job origin ([`JobOrigin::ALL`] order), then copies.
static BYTES: [AtomicU64; ORIGINS + 1] = [const { AtomicU64::new(0) }; ORIGINS + 1];
const COPY_BYTES: usize = ORIGINS;
static CPU_MICROS: AtomicU64 = AtomicU64::new(0);
/// Ended jobs by result (done, failed, unsupported) and origin.
static EPISODES: [[AtomicU64; ORIGINS]; 3] = [const { [const { AtomicU64::new(0) }; ORIGINS] }; 3];
const RESULTS: [&str; 3] = ["done", "failed", "unsupported"];
/// Analysis requests from the podcast page, by result.
static REQUESTS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
const REQUEST_RESULTS: [&str; 5] = ["queued", "deferred", "already", "unsupported", "limited"];
static DURATION_MICROS: AtomicU64 = AtomicU64::new(0);
static DURATION_COUNT: AtomicU64 = AtomicU64::new(0);

static COPY_MATCHED: AtomicU64 = AtomicU64::new(0);
static COPY_SAME_COPY: AtomicU64 = AtomicU64::new(0);
static COPY_DIFFERENT_COPY: AtomicU64 = AtomicU64::new(0);
static COPY_REJECTED_URL: AtomicU64 = AtomicU64::new(0);
static COPY_NOT_ALIGNED: AtomicU64 = AtomicU64::new(0);
static COPY_DAILY_CAP: AtomicU64 = AtomicU64::new(0);
static COPY_FAILED: AtomicU64 = AtomicU64::new(0);
static COPY_GONE: AtomicU64 = AtomicU64::new(0);

fn micros(d: Duration) -> u64 {
    u64::try_from(d.as_micros()).unwrap_or(u64::MAX)
}

/// Bytes downloaded by the workers, for a job of `origin` (`None`: a copy
/// request).
#[cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]
pub fn add_bytes(bytes: i64, origin: Option<JobOrigin>) {
    let slot = origin.map_or(COPY_BYTES, JobOrigin::index);
    BYTES[slot].fetch_add(u64::try_from(bytes).unwrap_or(0), Ordering::Relaxed);
}

/// CPU time of the analysis threads.
#[cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]
pub fn add_cpu(d: Duration) {
    CPU_MICROS.fetch_add(micros(d), Ordering::Relaxed);
}

/// A job of `origin` ended (a retry is not an end).
#[cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]
pub fn record_result(status: JobStatus, origin: JobOrigin) {
    let result = match status {
        JobStatus::Done => 0,
        JobStatus::Failed => 1,
        JobStatus::Unsupported => 2,
        JobStatus::Queued | JobStatus::Running => return,
    };
    EPISODES[result][origin.index()].fetch_add(1, Ordering::Relaxed);
}

/// An analysis request ended with `result` (an unknown result is not counted).
pub fn record_request(result: &str) {
    if let Some(i) = REQUEST_RESULTS.iter().position(|r| *r == result) {
        REQUESTS[i].fetch_add(1, Ordering::Relaxed);
    }
}

/// A copy request ended with `result` (an unknown result is not counted).
#[cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]
pub fn record_copy_result(result: &str) {
    let counter = match result {
        "matched" => &COPY_MATCHED,
        "same_copy" => &COPY_SAME_COPY,
        "different_copy" => &COPY_DIFFERENT_COPY,
        "rejected_url" => &COPY_REJECTED_URL,
        "not_aligned" => &COPY_NOT_ALIGNED,
        "daily_cap" => &COPY_DAILY_CAP,
        "failed" => &COPY_FAILED,
        "gone" => &COPY_GONE,
        _ => return,
    };
    counter.fetch_add(1, Ordering::Relaxed);
}

/// Wall time a worker spent on one claimed job.
#[cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]
pub fn record_duration(d: Duration) {
    DURATION_MICROS.fetch_add(micros(d), Ordering::Relaxed);
    DURATION_COUNT.fetch_add(1, Ordering::Relaxed);
}

fn seconds(micros: &AtomicU64) -> f64 {
    micros.load(Ordering::Relaxed) as f64 / 1_000_000.0
}

fn header(out: &mut String, name: &str, kind: &str, help: &str) {
    let _ = writeln!(out, "# HELP {name} {help}");
    let _ = writeln!(out, "# TYPE {name} {kind}");
}

/// Append the analysis metrics: gauges from `stats` (current job and segment
/// counts) and `reports` (segment reports), and the process counters.
pub fn render(out: &mut String, stats: &AnalysisStats, reports: i64) {
    header(
        out,
        "rpodder_analysis_jobs",
        "gauge",
        "Audio analysis jobs by status",
    );
    for (status, n) in [
        ("queued", stats.queued),
        ("running", stats.running),
        ("done", stats.done),
        ("failed", stats.failed),
        ("unsupported", stats.unsupported),
    ] {
        let _ = writeln!(out, "rpodder_analysis_jobs{{status=\"{status}\"}} {n}");
    }
    header(
        out,
        "rpodder_segments",
        "gauge",
        "Detected recurring segments by kind",
    );
    for (kind, n) in [
        ("intro", stats.intro),
        ("outro", stats.outro),
        ("ad", stats.ad),
        ("unknown", stats.unknown),
    ] {
        let _ = writeln!(out, "rpodder_segments{{kind=\"{kind}\"}} {n}");
    }
    header(
        out,
        "rpodder_segment_reports",
        "gauge",
        "Reports of wrongly marked segments (one per user and segment)",
    );
    let _ = writeln!(out, "rpodder_segment_reports {reports}");

    header(
        out,
        "rpodder_analysis_bytes_total",
        "counter",
        "Bytes downloaded for audio analysis",
    );
    let origins = JobOrigin::ALL.iter().map(|o| o.as_str()).chain(["copy"]);
    for (origin, counter) in origins.zip(&BYTES) {
        let _ = writeln!(
            out,
            "rpodder_analysis_bytes_total{{origin=\"{origin}\"}} {}",
            counter.load(Ordering::Relaxed)
        );
    }
    header(
        out,
        "rpodder_analysis_cpu_seconds_total",
        "counter",
        "CPU time of the analysis threads",
    );
    let _ = writeln!(
        out,
        "rpodder_analysis_cpu_seconds_total {}",
        seconds(&CPU_MICROS)
    );
    header(
        out,
        "rpodder_analysis_episodes_total",
        "counter",
        "Analysis jobs ended, by result and origin",
    );
    for (result, by_origin) in RESULTS.iter().zip(&EPISODES) {
        for (origin, counter) in JobOrigin::ALL.iter().zip(by_origin) {
            let _ = writeln!(
                out,
                "rpodder_analysis_episodes_total{{result=\"{result}\",origin=\"{}\"}} {}",
                origin.as_str(),
                counter.load(Ordering::Relaxed)
            );
        }
    }
    header(
        out,
        "rpodder_analysis_requests_total",
        "counter",
        "Analysis requests from the podcast page, by result",
    );
    for (result, counter) in REQUEST_RESULTS.iter().zip(&REQUESTS) {
        let _ = writeln!(
            out,
            "rpodder_analysis_requests_total{{result=\"{result}\"}} {}",
            counter.load(Ordering::Relaxed)
        );
    }
    header(
        out,
        "rpodder_copy_jobs_total",
        "counter",
        "Copy requests ended, by result",
    );
    for (result, counter) in [
        ("matched", &COPY_MATCHED),
        ("same_copy", &COPY_SAME_COPY),
        ("different_copy", &COPY_DIFFERENT_COPY),
        ("rejected_url", &COPY_REJECTED_URL),
        ("not_aligned", &COPY_NOT_ALIGNED),
        ("daily_cap", &COPY_DAILY_CAP),
        ("failed", &COPY_FAILED),
        ("gone", &COPY_GONE),
    ] {
        let _ = writeln!(
            out,
            "rpodder_copy_jobs_total{{result=\"{result}\"}} {}",
            counter.load(Ordering::Relaxed)
        );
    }
    header(
        out,
        "rpodder_analysis_duration_seconds",
        "summary",
        "Wall time spent processing one analysis job",
    );
    let _ = writeln!(
        out,
        "rpodder_analysis_duration_seconds_sum {}",
        seconds(&DURATION_MICROS)
    );
    let _ = writeln!(
        out,
        "rpodder_analysis_duration_seconds_count {}",
        DURATION_COUNT.load(Ordering::Relaxed)
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_gauges_and_counters() {
        record_result(JobStatus::Done, JobOrigin::Request);
        record_result(JobStatus::Queued, JobOrigin::Request);
        record_copy_result("matched");
        record_request("limited");
        record_request("nonsense");
        add_bytes(10, None);
        let stats = AnalysisStats {
            queued: 2,
            ad: 3,
            ..Default::default()
        };
        let mut out = String::new();
        render(&mut out, &stats, 7);
        assert!(
            out.contains("rpodder_analysis_jobs{status=\"queued\"} 2\n"),
            "{out}"
        );
        assert!(out.contains("rpodder_segments{kind=\"ad\"} 3\n"), "{out}");
        assert!(out.contains("rpodder_segment_reports 7\n"), "{out}");
        assert!(
            out.contains("rpodder_analysis_episodes_total{result=\"done\",origin=\"request\"} "),
            "{out}"
        );
        assert!(
            out.contains(
                "rpodder_analysis_episodes_total{result=\"unsupported\",origin=\"requeue\"} "
            ),
            "{out}"
        );
        for result in REQUEST_RESULTS {
            assert!(
                out.contains(&format!(
                    "rpodder_analysis_requests_total{{result=\"{result}\"}} "
                )),
                "{out}"
            );
        }
        assert!(
            out.contains("rpodder_analysis_bytes_total{origin=\"copy\"} "),
            "{out}"
        );
        assert!(
            out.contains("rpodder_analysis_bytes_total{origin=\"playing\"} "),
            "{out}"
        );
        assert!(
            out.contains("rpodder_copy_jobs_total{result=\"matched\"} "),
            "{out}"
        );
        assert!(
            out.contains("rpodder_copy_jobs_total{result=\"gone\"} "),
            "{out}"
        );
        assert!(
            out.contains("rpodder_analysis_duration_seconds_count "),
            "{out}"
        );
    }

    /// Up next jobs (origin `queue`) get their own series; copies keep theirs.
    #[test]
    fn queue_origin_has_its_own_series() {
        assert_ne!(COPY_BYTES, JobOrigin::Queue.index());
        add_bytes(7, Some(JobOrigin::Queue));
        record_result(JobStatus::Done, JobOrigin::Queue);
        assert!(BYTES[JobOrigin::Queue.index()].load(Ordering::Relaxed) >= 7);
        assert!(EPISODES[0][JobOrigin::Queue.index()].load(Ordering::Relaxed) >= 1);
        let mut out = String::new();
        render(&mut out, &AnalysisStats::default(), 0);
        assert!(
            out.contains("rpodder_analysis_bytes_total{origin=\"queue\"} "),
            "{out}"
        );
        assert!(
            out.contains("rpodder_analysis_episodes_total{result=\"done\",origin=\"queue\"} "),
            "{out}"
        );
        assert!(
            out.contains("rpodder_analysis_bytes_total{origin=\"copy\"} "),
            "{out}"
        );
    }
}
