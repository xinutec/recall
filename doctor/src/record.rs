//! The record's own faults, read from the server: requests it failed, minutes
//! a microphone shows twice, speech with no transcript, and work the models
//! have not got to. Any of them is a failure; each once went unnoticed for
//! days.

use crate::check::{Check, Verdict, check};
use audiocore::record_health::{ForgottenMinute, RecordHealth};
use chrono::{DateTime, Duration, Utc};

/// How far back a failed request counts, so it clears once the cause is fixed.
#[must_use]
pub fn fault_window() -> Duration {
    Duration::hours(24)
}

/// How far back, by recording time, a doubled minute counts. Longer, because a
/// clip can be transcribed days after it was recorded.
#[must_use]
pub fn doubled_window() -> Duration {
    Duration::days(14)
}

/// How long speech may wait for a transcript. The newest goes first, so only a
/// queue that has stopped, or a clip given up, takes longer.
#[must_use]
pub fn transcript_due() -> Duration {
    Duration::hours(3)
}

/// How long any model's job may wait: a long evening on every microphone is
/// done within a night.
#[must_use]
pub fn job_due() -> Duration {
    Duration::hours(24)
}

const FAULTS: &str = "no request failed on the server";
const FAULTS_EXPECTED: &str = "every save and page load in the last day answered";
const DOUBLED: &str = "no minute is shown twice";
const DOUBLED_EXPECTED: &str = "each mic's minute is transcribed once";
const UNTRANSCRIBED: &str = "all speech has a transcript";
const UNTRANSCRIBED_EXPECTED: &str = "speech is transcribed within three hours of arriving";
const WAITING: &str = "no model's work waits a day";
const WAITING_EXPECTED: &str = "the models keep up with what is recorded";

/// # Errors
/// A message for a skip line, naming what failed.
pub fn fetch(fleet: &crate::live::Fleet, now: DateTime<Utc>) -> Result<RecordHealth, String> {
    let ask = |since: DateTime<Utc>| {
        crate::live::get(fleet, "/sync/record/health")
            .query("since", &audiocore::instant::python_isoformat_utc(since))
            .call()
            .map_err(crate::live::describe)?
            .into_json::<RecordHealth>()
            .map_err(|e| format!("the fleet's answer did not parse ({e})"))
    };
    let recent = ask(now - fault_window())?;
    let fortnight = ask(now - doubled_window())?;
    Ok(RecordHealth {
        faults: recent.faults,
        doubled: fortnight.doubled,
        passes: recent.passes,
        forgotten: fortnight.forgotten,
        untranscribed: fortnight.untranscribed,
        waiting: recent.waiting,
    })
}

/// The minutes the server says were deleted on purpose; none if it did not
/// answer, so the loss it would explain still shows.
#[must_use]
pub fn forgotten(fetched: &Result<RecordHealth, String>) -> Vec<ForgottenMinute> {
    fetched
        .as_ref()
        .map_or_else(|_| Vec::new(), |health| health.forgotten.clone())
}

#[must_use]
pub fn record_checks(fetched: &Result<RecordHealth, String>, now: DateTime<Utc>) -> Vec<Check> {
    let health = match fetched {
        Ok(health) => health,
        Err(why) => return skipped(why),
    };
    let faults = match &health.faults.last {
        Some(last) if health.faults.count > 0 => (
            Verdict::Fail,
            format!(
                "{} request(s) failed in the last day; the newest: {} at {} ({})",
                health.faults.count, last.what, last.utc, last.error
            ),
        ),
        _ => (
            Verdict::Pass,
            "no request failed in the last day".to_owned(),
        ),
    };
    let doubled = match &health.doubled.last {
        Some(last) if health.doubled.count > 0 => (
            Verdict::Fail,
            format!(
                "{} minute(s) of the last fortnight show a mic's speech twice; the newest: {} at {}",
                health.doubled.count, last.source, last.start_utc
            ),
        ),
        _ => (
            Verdict::Pass,
            "no minute shown twice in the last fortnight".to_owned(),
        ),
    };
    vec![
        check("record", FAULTS, faults.0, faults.1, FAULTS_EXPECTED)
            .trend(health.faults.count as f64, "requests")
            .build(),
        check("record", DOUBLED, doubled.0, doubled.1, DOUBLED_EXPECTED)
            .trend(health.doubled.count as f64, "minutes")
            .build(),
        untranscribed_check(health, now),
        waiting_check(health, now),
    ]
}

fn untranscribed_check(health: &RecordHealth, now: DateTime<Utc>) -> Check {
    let late: Vec<_> = health
        .untranscribed
        .iter()
        .filter(|clip| now - clip.received_utc > transcript_due())
        .collect();
    let (verdict, observed) = match late.first() {
        Some(oldest) => (
            Verdict::Fail,
            format!(
                "{} clip(s) of speech from the last fortnight have no transcript, from any \
                 microphone; the oldest: {} at {}",
                late.len(),
                oldest.source,
                audiocore::instant::python_isoformat_utc(oldest.start_utc)
            ),
        ),
        None => (
            Verdict::Pass,
            "all speech from the last fortnight has a transcript".to_owned(),
        ),
    };
    check(
        "record",
        UNTRANSCRIBED,
        verdict,
        observed,
        UNTRANSCRIBED_EXPECTED,
    )
    .trend(late.len() as f64, "clips")
    .build()
}

fn waiting_check(health: &RecordHealth, now: DateTime<Utc>) -> Check {
    let hours = |since: DateTime<Utc>| (now - since).num_minutes().max(0) as f64 / 60.0;
    let oldest = health.waiting.iter().min_by_key(|w| w.oldest_utc);
    let (verdict, observed) = match oldest {
        Some(w) if now - w.oldest_utc > job_due() => (
            Verdict::Fail,
            format!(
                "{} {} job(s) wait, one of them for {:.0} h: is its runner working?",
                w.count,
                w.kind,
                hours(w.oldest_utc)
            ),
        ),
        Some(w) => (
            Verdict::Pass,
            format!(
                "the longest wait is {:.1} h ({})",
                hours(w.oldest_utc),
                w.kind
            ),
        ),
        None => (Verdict::Pass, "nothing waits".to_owned()),
    };
    check("record", WAITING, verdict, observed, WAITING_EXPECTED)
        .trend(oldest.map_or(0.0, |w| hours(w.oldest_utc)), "hours")
        .build()
}

fn skipped(why: &str) -> Vec<Check> {
    [
        (FAULTS, FAULTS_EXPECTED),
        (DOUBLED, DOUBLED_EXPECTED),
        (UNTRANSCRIBED, UNTRANSCRIBED_EXPECTED),
        (WAITING, WAITING_EXPECTED),
    ]
    .into_iter()
    .map(|(label, expected)| {
        check("record", label, Verdict::Skip, why.to_owned(), expected).build()
    })
    .collect()
}

#[must_use]
pub fn unconfigured() -> Vec<Check> {
    skipped("no fleet configured — pass --fleet and set RECALL_SYNC_TOKEN")
}
