//! What the doctor asks the record about: requests that failed on our side,
//! and minutes a mic has shown twice (`recalld::record_health`).

use chrono::{DateTime, Utc};
use recalld::record_health::{
    doubled_minutes, fault_log, faults_since, measure, untranscribed, waiting,
};

fn at(raw: &str) -> DateTime<Utc> {
    raw.parse().expect("an instant")
}

#[test]
fn faults_are_counted_from_the_window_start_and_the_newest_is_named() {
    let dir = tempfile::tempdir().expect("tmp");
    let log = dir.path().join("faults.jsonl");
    std::fs::write(
        &log,
        concat!(
            r#"{"utc":"2026-09-26T20:05:57Z","what":"correct","error":"database is locked"}"#,
            "\n",
            r#"{"utc":"2026-09-28T15:25:53Z","what":"correct","error":"database is locked"}"#,
            "\n",
            "a line that is not json\n",
            r#"{"utc":"2026-09-28T15:30:00Z","what":"no-speech","error":"disk I/O error"}"#,
            "\n",
        ),
    )
    .expect("log");

    let faults = faults_since(&log, at("2026-09-28T00:00:00Z")).expect("read");

    assert_eq!(faults.count, 2);
    let last = faults.last.expect("the newest");
    assert_eq!(last.what, "no-speech");
    assert_eq!(last.error, "disk I/O error");
}

#[test]
fn no_fault_log_yet_is_no_faults() {
    let dir = tempfile::tempdir().expect("tmp");

    let faults =
        faults_since(&dir.path().join("faults.jsonl"), at("2026-09-28T00:00:00Z")).expect("read");

    assert_eq!(faults.count, 0);
    assert!(faults.last.is_none());
}

/// Only this test sets the process's fault log: it is set once, at startup.
#[test]
fn a_fault_answered_as_500_is_kept_in_the_fault_log() {
    let dir = tempfile::tempdir().expect("tmp");
    let log = dir.path().join("faults.jsonl");
    recalld::route::keep_faults_in(log.clone());

    let _ = recalld::route::faulted("record health test", &"it broke");

    let faults = faults_since(&log, at("2026-01-01T00:00:00Z")).expect("read");
    let last = faults.last.expect("kept");
    assert_eq!(last.what, "record health test");
    assert_eq!(last.error, "it broke");
}

fn meaning() -> rusqlite::Connection {
    let conn = rusqlite::Connection::open_in_memory().expect("mem");
    recalld::meaning_schema::ensure(&conn).expect("schema");
    conn.execute_batch(
        "INSERT INTO sources (id, name, kind) VALUES ('pixel5', 'pixel5', 'tcp_pcm');",
    )
    .expect("source");
    conn
}

/// A clip of `pixel5` a minute long, with `lines` visible lines.
fn clip(conn: &rusqlite::Connection, start: &str, ext: &str, lines: usize) {
    let start = at(start);
    let end = start + chrono::Duration::seconds(60);
    let iso = |t: DateTime<Utc>| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
    conn.execute(
        "INSERT INTO audio_segments (source_id, path, start_utc, end_utc, sample_rate, channels)
         VALUES ('pixel5', ?1, ?2, ?3, 16000, 1)",
        (
            format!("/data/pixel5/{}.{ext}", start.timestamp()),
            iso(start),
            iso(end),
        ),
    )
    .expect("clip");
    let id = conn.last_insert_rowid();
    for _ in 0..lines {
        conn.execute(
            "INSERT INTO rendered_lines (audio_segment_id, start_utc, end_utc, text, asr_model, tier)
             VALUES (?1, ?2, ?2, 'words', 'whisper', 'transcribed')",
            (id, iso(start)),
        )
        .expect("line");
    }
}

#[test]
fn a_minute_shown_from_two_copies_is_counted() {
    let conn = meaning();
    clip(&conn, "2026-09-28T13:16:15Z", "flac", 3);
    clip(&conn, "2026-09-28T13:16:16Z", "wav", 3);

    let doubled = doubled_minutes(&conn, at("2026-09-28T00:00:00Z")).expect("count");

    assert_eq!(doubled.count, 1);
    let last = doubled.last.expect("named");
    assert_eq!(last.source, "pixel5");
}

#[test]
fn a_copy_whose_lines_are_hidden_is_not_doubled() {
    let conn = meaning();
    clip(&conn, "2026-09-28T13:16:15Z", "flac", 3);
    clip(&conn, "2026-09-28T13:16:16Z", "wav", 0);

    assert_eq!(
        doubled_minutes(&conn, at("2026-09-28T00:00:00Z"))
            .expect("count")
            .count,
        0
    );
}

#[test]
fn a_mics_next_minute_and_an_old_double_are_not_counted() {
    let conn = meaning();
    clip(&conn, "2026-09-28T13:16:15Z", "flac", 3);
    clip(&conn, "2026-09-28T13:17:15Z", "flac", 3);
    clip(&conn, "2026-09-20T10:00:00Z", "flac", 3);
    clip(&conn, "2026-09-20T10:00:01Z", "wav", 3);

    assert_eq!(
        doubled_minutes(&conn, at("2026-09-28T00:00:00Z"))
            .expect("count")
            .count,
        0
    );
}

/// An unreadable log is reported as a fault, not as a route that fails: the
/// doctor then says what is wrong instead of skipping.
#[test]
fn a_fault_log_that_cannot_be_read_is_itself_a_fault() {
    let dir = tempfile::tempdir().expect("tmp");
    let conn = recalld::work::open_write(dir.path()).expect("recall db");
    recalld::meaning_schema::ensure(&conn).expect("schema");
    drop(conn);
    // A directory where the log should be: reading it fails.
    std::fs::create_dir_all(fault_log(dir.path())).expect("a directory in the way");

    let health = measure(dir.path(), at("2026-09-28T00:00:00Z")).expect("measured");

    assert_eq!(health.faults.count, 1);
    assert_eq!(
        health.faults.last.expect("named").what,
        "reading the fault log"
    );
}

/// A span an operator forgot (`recalld forget-span`) is no loss: the doctor is
/// told each forgotten minute since the window start.
#[test]
fn forgotten_minutes_since_the_window_start_are_named() {
    let dir = tempfile::tempdir().expect("tmp");
    let conn = recalld::work::open_write(dir.path()).expect("recall db");
    recalld::meaning_schema::ensure(&conn).expect("schema");
    conn.execute_batch(
        "INSERT INTO deleted_segments (source_id, start_utc, deleted_utc) VALUES
         ('usb', '2026-09-27T23:59:00+00:00', '2026-09-28T10:00:00+00:00'),
         ('usb', '2026-09-28T08:29:00+00:00', '2026-09-28T10:00:00+00:00'),
         ('usb', '2026-09-28T08:30:00+00:00', '2026-09-28T10:00:00+00:00');",
    )
    .expect("tombstones");
    drop(conn);

    let health = measure(dir.path(), at("2026-09-28T00:00:00Z")).expect("measured");

    let usb = transcript::SourceId::parse("usb").expect("a source id");
    let named: Vec<(transcript::SourceId, DateTime<Utc>)> = health
        .forgotten
        .into_iter()
        .map(|m| (m.source, m.start_utc))
        .collect();
    assert_eq!(
        named,
        [
            (usb.clone(), at("2026-09-28T08:29:00Z")),
            (usb, at("2026-09-28T08:30:00Z")),
        ]
    );
}

/// A clip of `source` with `speech` seconds on it, and its transcription: none
/// queued, or one that ended, well or not.
fn heard(root: &std::path::Path, source: &str, stamp: &str, speech: f64, ended: Option<bool>) {
    let ingest = recalld::store::open(root).expect("ingest");
    let filename = format!("{source}-{stamp}.flac");
    let start = audiocore::names::parse(source, &filename)
        .expect("a segment name")
        .start_utc;
    recalld::store::insert(
        &ingest,
        &recalld::store::Row {
            source: transcript::SourceId::parse(source).expect("source"),
            filename: filename.clone(),
            received_utc: audiocore::instant::IngestStamp::of(
                start.utc() + chrono::Duration::minutes(2),
            ),
            start_utc: start,
            bytes: 1,
            sha256: "x".into(),
            sent_utc: None,
        },
    )
    .expect("row");
    ingest
        .execute(
            "INSERT INTO segment_speech (filename, source, speech_seconds, computed_utc, regions)
             VALUES (?1, ?2, ?3, '2026-12-10T16:26:00Z', '[]')",
            rusqlite::params![filename, source, speech],
        )
        .expect("speech");
    let Some(ok) = ended else { return };
    ingest
        .execute(
            "INSERT INTO jobs (kind, filename, created_utc) VALUES ('transcribe-segment', ?1, '2026-12-10T16:26:00Z')",
            [&filename],
        )
        .expect("job");
    let id = audiocore::work::JobId::from_stored(ingest.last_insert_rowid());
    let result = format!(r#"{{"ok":{ok},"result":{{"language":"nl","segments":[]}}}}"#);
    assert!(recalld::queue::done(root, id, &result, at("2026-12-10T16:30:00Z")).expect("done"));
}

/// Two people's recorders: p's Mac mic and phone, m's phone.
fn recorders(root: &std::path::Path) -> rusqlite::Connection {
    drop(recalld::store::open(root).expect("ingest"));
    let meaning = recalld::work::open_write(root).expect("meaning");
    recalld::meaning_schema::ensure(&meaning).expect("schema");
    meaning
        .execute_batch(
            "INSERT INTO sources (id, name, kind, owner) VALUES
                 ('usb', 'USB', 'coreaudio', 'p'), ('phone', 'Phone', 'tcp_pcm', 'p'),
                 ('theirs', 'Theirs', 'tcp_pcm', 'm');",
        )
        .expect("sources");
    meaning
}

#[test]
fn speech_nobody_can_read_is_listed_and_a_minute_another_mic_covers_is_not() {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path();
    let meaning = recorders(root);
    // Given up on by every microphone of its owner's: nobody can read it.
    heard(root, "usb", "20261210T162354", 14.0, Some(false));
    heard(root, "phone", "20261210T162357", 12.0, Some(false));
    // One microphone's transcript is enough, whoever else gave up.
    heard(root, "usb", "20261210T170000", 30.0, Some(false));
    heard(root, "phone", "20261210T170020", 30.0, Some(true));
    // Another person's transcript of the same minute is not.
    heard(root, "usb", "20261210T180000", 30.0, None);
    heard(root, "theirs", "20261210T180000", 30.0, Some(true));
    // Silence, and speech from before the window, have nothing to say.
    heard(root, "usb", "20261210T190000", 0.0, None);
    heard(root, "usb", "20261101T190000", 9.0, None);
    let ingest = recalld::store::open(root).expect("ingest");

    let found = untranscribed(&meaning, &ingest, at("2026-12-01T00:00:00Z")).expect("read");

    let named: Vec<(&str, String)> = found
        .iter()
        .map(|c| (c.source.as_str(), c.start_utc.to_rfc3339()))
        .collect();
    assert_eq!(
        named,
        [
            ("usb", "2026-12-10T16:23:54+00:00".to_owned()),
            ("phone", "2026-12-10T16:23:57+00:00".to_owned()),
            ("usb", "2026-12-10T18:00:00+00:00".to_owned()),
        ]
    );
    assert_eq!(found[0].received_utc, at("2026-12-10T16:25:54Z"));
}

#[test]
fn open_jobs_are_counted_by_kind_with_the_longest_wait() {
    let dir = tempfile::tempdir().expect("tmp");
    let ingest = recalld::store::open(dir.path()).expect("ingest");
    ingest
        .execute_batch(
            "INSERT INTO jobs (kind, filename, created_utc, done_utc) VALUES
                 ('transcribe-segment', 'a', '2026-12-10T10:00:00Z', NULL),
                 ('transcribe-segment', 'b', '2026-12-10T09:00:00Z', NULL),
                 ('transcribe-segment', 'c', '2026-12-10T01:00:00Z', '2026-12-10T02:00:00Z'),
                 ('diarize-segment', 'c', '2026-12-10T02:00:00Z', NULL);",
        )
        .expect("jobs");

    let open = waiting(&ingest).expect("read");

    let seen: Vec<(&str, usize, String)> = open
        .iter()
        .map(|w| (w.kind.as_str(), w.count, w.oldest_utc.to_rfc3339()))
        .collect();
    assert_eq!(
        seen,
        [
            ("diarize-segment", 1, "2026-12-10T02:00:00+00:00".to_owned()),
            (
                "transcribe-segment",
                2,
                "2026-12-10T09:00:00+00:00".to_owned()
            ),
        ]
    );
}
