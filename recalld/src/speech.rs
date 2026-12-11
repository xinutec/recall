//! How much of each delivered segment is speech, and where: one row per blob.
//! Liveness wants "someone is speaking", not "bytes arrived"; the queue refuses
//! a segment measured silent, since a model asked about silence invents text;
//! render drops a silence phrase where no speech was heard.
//!
//! Bounded batches, newest first, so liveness does not wait behind backfill.

use crate::store;
use audiocore::instant::IngestStamp;
use audiocore::vad::{Detector, Region};
use rusqlite::Connection;
use std::path::Path;
use transcript::render::Speech;

crate::statements! {
    RECORD: Ingest =
        "INSERT OR IGNORE INTO segment_speech
                 (filename, source, speech_seconds, computed_utc, regions)
             VALUES (?1, ?2, ?3, ?4, ?5)";
    UNMEASURED: Ingest =
        "SELECT s.filename, s.source FROM segments s
         LEFT JOIN segment_speech p ON p.filename = s.filename
         WHERE p.filename IS NULL
         ORDER BY s.start_utc DESC, s.filename DESC LIMIT ?1";
    HEARD: Ingest =
        "SELECT speech_seconds, regions FROM segment_speech WHERE filename = ?1";
    SOURCES: Ingest = "SELECT DISTINCT source FROM segments";
    /// One source's newest segment, and newest that may hold speech: both by
    /// `segments_source_start`, from the newest back.
    LIVENESS: Ingest =
        "SELECT (SELECT MAX(start_utc) FROM segments WHERE source = ?1),
                (SELECT s.start_utc FROM segments s
                     LEFT JOIN segment_speech p ON p.filename = s.filename
                     WHERE s.source = ?1
                       AND (p.filename IS NULL OR p.speech_seconds != 0.0)
                     ORDER BY s.start_utc DESC LIMIT 1)";
}

pub use audiocore::vad::UNKNOWN_SECONDS;

/// Measure up to `batch` unmeasured segments, newest first. Returns rows
/// written. The detector loads once per batch (~2 s, against ~0.5 s a clip).
///
/// # Errors
/// Only for database failures. An undecodable blob is stored as
/// `UNKNOWN_SECONDS`, so it is not revisited.
pub fn scan_once(root: &Path, batch: usize) -> rusqlite::Result<usize> {
    let conn = store::open(root)?;
    let pending = unmeasured(&conn, batch)?;
    if pending.is_empty() {
        return Ok(0);
    }
    let mut detector = match Detector::load() {
        Ok(detector) => detector,
        Err(err) => {
            // A deployment fault, not a silent room: write nothing.
            tracing::error!(%err, "speech detector unavailable; leaving segments unmeasured");
            return Ok(0);
        }
    };
    let mut written = 0;
    for (filename, source) in pending {
        let found = detector.speech_regions(&root.join("ingest").join(&source).join(&filename));
        let seconds = found.as_ref().map_or(UNKNOWN_SECONDS, |regions| {
            regions.iter().map(Region::seconds).sum()
        });
        RECORD.execute(
            &conn,
            (
                &filename,
                &source,
                seconds,
                IngestStamp::now(),
                regions_json(found.ok().as_deref())?,
            ),
        )?;
        written += 1;
    }
    Ok(written)
}

fn unmeasured(conn: &Connection, limit: usize) -> rusqlite::Result<Vec<(String, String)>> {
    let mut stmt = UNMEASURED.prepare(conn)?;
    let rows = stmt.query_map([limit as u32], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

/// The stored spelling of a blob's regions; JSON `null` for "could not look".
fn regions_json(regions: Option<&[Region]>) -> rusqlite::Result<String> {
    let spans: Option<Vec<[f64; 2]>> =
        regions.map(|found| found.iter().map(|r| [r.start, r.end]).collect());
    serde_json::to_string(&spans).map_err(|err| rusqlite::Error::ToSqlConversionFailure(err.into()))
}

/// What the pass found in one clip, as render reads it: each part `None`
/// until measured, and seconds `None` too where it could not decode.
/// Regions are stored as JSON `[[start, end], ...]`, or `null` when the clip
/// could not be decoded.
///
/// # Errors
/// On database failure, or regions this module did not write.
pub fn evidence(ingest: &Connection, filename: &str) -> rusqlite::Result<Speech> {
    use rusqlite::OptionalExtension as _;
    let Some((seconds, regions)) = HEARD
        .query_row(ingest, [filename], |r| {
            Ok((r.get::<_, f64>(0)?, r.get::<_, Option<String>>(1)?))
        })
        .optional()?
    else {
        return Ok(Speech::default());
    };
    let regions = match regions {
        None => None,
        Some(raw) => serde_json::from_str::<Option<Vec<(f64, f64)>>>(&raw).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, err.into())
        })?,
    };
    Ok(Speech {
        seconds: (seconds >= 0.0).then_some(seconds),
        regions,
    })
}

/// One source's newest delivered capture ("is it running") and newest
/// possible speech ("is a voice captured").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Liveness {
    pub source: transcript::SourceId,
    pub delivered: IngestStamp,
    /// `None`: nothing delivered may hold speech.
    pub speech: Option<IngestStamp>,
}

/// Every source's [`Liveness`]: unmeasured and undecodable segments count,
/// since not looked at is not silence.
///
/// # Errors
/// On database failure.
pub fn liveness_by_source(conn: &Connection) -> rusqlite::Result<Vec<Liveness>> {
    let mut stmt = SOURCES.prepare(conn)?;
    let sources = stmt
        .query_map([], |r| crate::sql::source_id(r, 0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    liveness_of(conn, &sources)
}

/// [`Liveness`] of each of `sources` that delivered anything.
///
/// # Errors
/// On database failure.
pub fn liveness_of(
    conn: &Connection,
    sources: &[transcript::SourceId],
) -> rusqlite::Result<Vec<Liveness>> {
    let mut stmt = LIVENESS.prepare(conn)?;
    let mut found = Vec::new();
    for source in sources {
        let (delivered, speech): (Option<IngestStamp>, Option<IngestStamp>) =
            stmt.query_row([source.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))?;
        if let Some(delivered) = delivered {
            found.push(Liveness {
                source: source.clone(),
                delivered,
                speech,
            });
        }
    }
    Ok(found)
}
