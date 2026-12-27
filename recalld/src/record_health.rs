//! The record's own faults, for the doctor: requests that failed on our side
//! ([`crate::route`] keeps them), minutes a microphone shows twice, minutes an
//! operator deleted ([`crate::forget`]), speech with no transcript, and how
//! each background pass ([`crate::passes`]) and model queue is doing.
//!
//! The fleet measures, the doctor grades (`doctor/src/record.rs`), as for the
//! live tier.

use crate::same_speech::{COPY_SECONDS, same_span};
use audiocore::instant::IngestStamp;
use audiocore::job::Kind;
use audiocore::record_health::{
    Doubled, DoubledMinute, Fault, Faults, ForgottenMinute, RecordHealth, Untranscribed, Waiting,
};
use chrono::{DateTime, Duration, Utc};
use rusqlite::Connection;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

crate::statements! {
    /// Tombstoned minutes recorded since ?1, oldest first.
    FORGOTTEN: Meaning =
        "SELECT source_id, start_utc FROM deleted_segments WHERE start_utc >= ?1 ORDER BY start_utc";
    /// Pairs of one mic's clips since ?1 starting within ?2 seconds of each
    /// other, both with lines showing: the candidates [`doubled_minutes`]
    /// holds to [`same_span`]. Newest first.
    COPY_CANDIDATES: Meaning =
        "SELECT a.source_id, a.start_utc, a.end_utc, b.start_utc, b.end_utc
         FROM audio_segments a
         JOIN audio_segments b
           ON b.source_id = a.source_id AND b.id > a.id
          AND b.start_utc BETWEEN strftime('%Y-%m-%dT%H:%M:%S', a.start_utc, printf('-%d seconds', ?2))
                              AND strftime('%Y-%m-%dT%H:%M:%S', a.start_utc, printf('+%d seconds', ?2 + 1))
         WHERE a.start_utc >= ?1
           AND EXISTS (SELECT 1 FROM rendered_lines t WHERE t.audio_segment_id = a.id
                         AND t.hidden_reason IS NULL)
           AND EXISTS (SELECT 1 FROM rendered_lines t WHERE t.audio_segment_id = b.id
                         AND t.hidden_reason IS NULL)
         ORDER BY a.start_utc DESC";
    /// Clips since ?1 with speech on them, and whether each was transcribed: a
    /// transcription that succeeds queues its ?2, a diarization, in the same
    /// write (`queue::done`), so no result is read.
    HEARD: Ingest =
        "SELECT s.source, s.start_utc, s.received_utc,
                EXISTS (SELECT 1 FROM jobs d WHERE d.kind = ?2 AND d.filename = s.filename)
         FROM segments s
         JOIN segment_speech p ON p.filename = s.filename
         WHERE s.start_utc >= ?1 AND p.speech_seconds > 0.0
         ORDER BY s.start_utc, s.filename";
    OWNERS: Meaning = "SELECT id, owner FROM sources";
    OPEN_JOBS: Ingest =
        "SELECT kind, count(*), min(created_utc) FROM jobs
         WHERE done_utc IS NULL GROUP BY kind ORDER BY kind";
}

/// How far apart two microphones' clips of one minute start at most: each
/// recorder cuts its own minutes.
const SAME_MINUTE_SECONDS: i64 = 30;

/// Where the faults [`crate::route`] keeps are, under the data root.
pub fn fault_log(root: &Path) -> std::path::PathBuf {
    root.join("logs").join("faults.jsonl")
}

/// The faults kept since `since`. No log yet is no faults; a line that does
/// not read is skipped, since a torn last line must not hide the rest.
///
/// # Errors
/// If the log exists and cannot be read.
pub fn faults_since(log: &Path, since: DateTime<Utc>) -> std::io::Result<Faults> {
    let text = match std::fs::read_to_string(log) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Faults::default()),
        Err(err) => return Err(err),
    };
    let mut faults = Faults::default();
    for fault in text
        .lines()
        .filter_map(|l| serde_json::from_str::<Fault>(l).ok())
    {
        let recent = DateTime::parse_from_rfc3339(&fault.utc).is_ok_and(|t| t >= since);
        if recent {
            faults.count += 1;
            faults.last = Some(fault);
        }
    }
    Ok(faults)
}

/// The minutes shown twice since `since`.
///
/// # Errors
/// If the database refuses.
pub fn doubled_minutes(meaning: &Connection, since: DateTime<Utc>) -> rusqlite::Result<Doubled> {
    let span = |start: &str, end: &str| {
        transcript::Span::new(
            transcript::Instant::parse(start)?,
            transcript::Instant::parse(end)?,
        )
    };
    let mut stmt = COPY_CANDIDATES.prepare(meaning)?;
    let rows = stmt.query_map(
        (
            audiocore::instant::python_isoformat_utc(since),
            COPY_SECONDS,
        ),
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        },
    )?;
    let mut minutes = Vec::new();
    for row in rows {
        let (source, a_start, a_end, b_start, b_end) = row?;
        if let (Some(a), Some(b)) = (span(&a_start, &a_end), span(&b_start, &b_end))
            && same_span(a, b)
        {
            minutes.push(DoubledMinute {
                source,
                start_utc: a_start,
            });
        }
    }
    Ok(Doubled {
        count: minutes.len(),
        last: minutes.into_iter().next(),
    })
}

/// Minutes deleted on purpose, recorded since `since`.
///
/// # Errors
/// If the database refuses.
pub fn forgotten_minutes(
    meaning: &Connection,
    since: DateTime<Utc>,
) -> rusqlite::Result<Vec<ForgottenMinute>> {
    let mut stmt = FORGOTTEN.prepare(meaning)?;
    let rows = stmt.query_map([audiocore::instant::Stamp::of(since)], |r| {
        let start: audiocore::instant::Stamp = r.get(1)?;
        Ok(ForgottenMinute {
            source: crate::sql::source_id(r, 0)?,
            start_utc: start.utc(),
        })
    })?;
    rows.collect()
}

/// Speech recorded since `since` that nobody can read: no transcript of the
/// clip, nor of the same minute from another of its owner's microphones.
///
/// # Errors
/// If either database refuses.
pub fn untranscribed(
    meaning: &Connection,
    ingest: &Connection,
    since: DateTime<Utc>,
) -> rusqlite::Result<Vec<Untranscribed>> {
    let owners: HashMap<String, Option<String>> = OWNERS
        .prepare(meaning)?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut transcribed: BTreeSet<(Option<&str>, DateTime<Utc>)> = BTreeSet::new();
    let mut waiting = Vec::new();
    let mut stmt = HEARD.prepare(ingest)?;
    let mut rows = stmt.query((IngestStamp::of(since), Kind::DiarizeSegment))?;
    while let Some(r) = rows.next()? {
        let clip = Untranscribed {
            source: crate::sql::source_id(r, 0)?,
            start_utc: r.get::<_, IngestStamp>(1)?.utc(),
            received_utc: r.get::<_, IngestStamp>(2)?.utc(),
        };
        let owner = owners.get(clip.source.as_str()).and_then(Option::as_deref);
        if r.get(3)? {
            transcribed.insert((owner, clip.start_utc));
        } else {
            waiting.push((owner, clip));
        }
    }
    let near = Duration::seconds(SAME_MINUTE_SECONDS);
    Ok(waiting
        .into_iter()
        .filter(|(owner, clip)| {
            let minute = (*owner, clip.start_utc - near)..=(*owner, clip.start_utc + near);
            transcribed.range(minute).next().is_none()
        })
        .map(|(_, clip)| clip)
        .collect())
}

/// The open jobs, by kind.
///
/// # Errors
/// If the database refuses.
pub fn waiting(ingest: &Connection) -> rusqlite::Result<Vec<Waiting>> {
    OPEN_JOBS
        .prepare(ingest)?
        .query_map([], |r| {
            Ok(Waiting {
                kind: r.get(0)?,
                count: r.get::<_, u32>(1)? as usize,
                oldest_utc: r.get::<_, IngestStamp>(2)?.utc(),
            })
        })?
        .collect()
}

/// All of it, for the route.
///
/// # Errors
/// If the database refuses.
pub fn measure(root: &Path, since: DateTime<Utc>) -> rusqlite::Result<RecordHealth> {
    // A log that cannot be read is reported as a fault of its own, so the
    // doctor says so rather than the route failing on it.
    let faults = faults_since(&fault_log(root), since).unwrap_or_else(|err| Faults {
        count: 1,
        last: Some(Fault {
            utc: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            what: "reading the fault log".to_owned(),
            error: err.to_string(),
        }),
    });
    let meaning = crate::reads::open(root)?;
    let ingest = crate::store::open(root)?;
    Ok(RecordHealth {
        faults,
        doubled: doubled_minutes(&meaning, since)?,
        passes: crate::passes::PASSES.report(),
        forgotten: forgotten_minutes(&meaning, since)?,
        untranscribed: untranscribed(&meaning, &ingest, since)?,
        waiting: waiting(&ingest)?,
    })
}
