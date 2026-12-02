//! Uploaded meetings: the list, the guards that keep household capture out of
//! reach, and the transcript export.

use audiocore::instant::IngestStamp;
use audiocore::job::Kind;
use recalld::sessions::{
    self, ExportTurn, SessionError, clean_transcript, parse_language, rediarize, rename,
    set_language,
};
use rusqlite::Connection;
use transcript::SourceId;

const NOW: &str = "2026-09-07T09:00:00+00:00";

fn schema(conn: &Connection) {
    recalld::meaning_schema::ensure(conn).expect("schema");
}

fn source(conn: &Connection, id: &str, kind: &str) {
    conn.execute(
        "INSERT INTO sources (id, name, kind) VALUES (?1, ?1, ?2)",
        (id, kind),
    )
    .expect("source");
}

fn segment(conn: &Connection, source: &str, start: &str, end: &str) -> i64 {
    conn.execute(
        "INSERT INTO audio_segments (source_id, path, start_utc, end_utc, sample_rate, channels)
         VALUES (?1, 'x', ?2, ?3, 16000, 1)",
        (source, start, end),
    )
    .expect("segment");
    conn.last_insert_rowid()
}

fn turn(
    conn: &Connection,
    seg: i64,
    start: &str,
    text: &str,
    label: Option<&str>,
    cluster: Option<&str>,
) {
    conn.execute(
        "INSERT INTO rendered_lines
             (audio_segment_id, source_id, start_utc, end_utc, text, asr_model, speaker_label,
              speaker_cluster, tier)
         VALUES (?1, (SELECT source_id FROM audio_segments WHERE id = ?1), ?2, ?2, ?3, 'whisper',
                 ?4, ?5, 'diarized')",
        (seg, start, text, label, cluster),
    )
    .expect("turn");
}

fn db() -> Connection {
    let conn = Connection::open_in_memory().expect("open");
    schema(&conn);
    conn
}

#[test]
fn only_uploaded_sessions_are_listed_never_the_household_capture() {
    // The continuous archive is not a session.
    let conn = db();
    source(&conn, "meeting-1", "upload");
    source(&conn, "usb", "coreaudio");
    let m = segment(
        &conn,
        "meeting-1",
        "2026-07-03T09:50:00+00:00",
        "2026-07-03T10:20:00+00:00",
    );
    let u = segment(
        &conn,
        "usb",
        "2026-07-03T09:00:00+00:00",
        "2026-07-03T11:00:00+00:00",
    );
    turn(
        &conn,
        m,
        "2026-07-03T09:51:00+00:00",
        "hello",
        Some("Dr Smith"),
        None,
    );
    turn(
        &conn,
        u,
        "2026-07-03T09:05:00+00:00",
        "kitchen noise",
        None,
        None,
    );

    let out = sessions::sessions(&conn).expect("list");

    assert_eq!(out.items.len(), 1);
    assert_eq!(out.items[0].id, "meeting-1");
    assert_eq!(out.items[0].turn_count, 1);
}

#[test]
fn a_session_with_no_turns_still_lists_with_an_empty_speaker_set() {
    // A new upload is listed at once, at 0 turns.
    let conn = db();
    source(&conn, "meeting-1", "upload");
    segment(
        &conn,
        "meeting-1",
        "2026-07-03T09:50:00+00:00",
        "2026-07-03T10:20:00+00:00",
    );

    let out = sessions::sessions(&conn).expect("list");

    assert_eq!(out.items[0].turn_count, 0);
    assert!(out.items[0].speakers.is_empty());
}

#[test]
fn renaming_a_session_changes_its_displayed_title() {
    let conn = db();
    source(&conn, "meeting-1", "upload");

    rename(&conn, "meeting-1", "Neuro-oncology clinic").expect("renamed");

    let name: String = conn
        .query_row("SELECT name FROM sources WHERE id = 'meeting-1'", [], |r| {
            r.get(0)
        })
        .expect("read back");
    assert_eq!(name, "Neuro-oncology clinic");
}

#[test]
fn renaming_the_household_archive_is_refused() {
    let conn = db();
    source(&conn, "usb", "coreaudio");

    let err = rename(&conn, "usb", "nice try").expect_err("must refuse");

    assert!(matches!(err, SessionError::NotAnUpload), "got {err:?}");
    let name: String = conn
        .query_row("SELECT name FROM sources WHERE id = 'usb'", [], |r| {
            r.get(0)
        })
        .expect("read back");
    assert_eq!(name, "usb", "the archive's name is untouched");
}

#[test]
fn renaming_a_session_that_does_not_exist_is_a_miss_not_a_refusal() {
    let conn = db();

    let err = rename(&conn, "meeting-nope", "x").expect_err("must fail");

    assert!(matches!(err, SessionError::Missing), "got {err:?}");
}

/// A meeting whose clips are delivered, transcribed and diarized: the shape
/// `rediarize` acts on. Returns the data root.
fn diarized_meeting(source: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    let meaning = recalld::work::open_write(root).expect("meaning");
    recalld::meaning_schema::ensure(&meaning).expect("schema");
    meaning
        .execute(
            "INSERT INTO sources (id, name, kind) VALUES (?1, ?1, 'upload')",
            [source],
        )
        .expect("source");
    let ingest = recalld::store::open(root).expect("ingest");
    recalld::ingest_schema::ensure(&ingest).expect("jobs");
    for stamp in ["20260703T095000", "20260703T100000"] {
        let filename = format!("{source}-{stamp}.mp3");
        recalld::store::insert(
            &ingest,
            &recalld::store::Row {
                source: SourceId::parse(source).expect("source id"),
                filename: filename.clone(),
                start_utc: IngestStamp::parse("2026-07-03T09:50:00Z").expect("instant"),
                bytes: 1,
                sha256: "x".to_owned(),
                received_utc: IngestStamp::parse(NOW).expect("instant"),
                sent_utc: None,
            },
        )
        .expect("blob");
        for kind in ["transcribe-segment", "diarize-segment"] {
            ingest
                .execute(
                    "INSERT INTO jobs (kind, filename, state, created_utc, done_utc, result)
                     VALUES (?1, ?2, 'done', ?3, ?3, '{\"ok\":true}')",
                    (kind, &filename, NOW),
                )
                .expect("job");
        }
    }
    dir
}

fn open_jobs(root: &std::path::Path, kind: &str) -> i64 {
    recalld::store::open(root)
        .expect("ingest")
        .query_row(
            "SELECT count(*) FROM jobs WHERE kind = ?1 AND state = 'queued' AND done_utc IS NULL",
            [kind],
            |r| r.get(0),
        )
        .expect("count")
}

#[test]
fn rediarizing_requeues_every_clip_of_the_meeting_and_nothing_else() {
    let dir = diarized_meeting("meeting-1");
    let root = dir.path();
    let meaning = recalld::work::open_write(root).expect("meaning");
    let ingest = recalld::store::open(root).expect("ingest");

    let requeued = rediarize(&meaning, &ingest, "meeting-1").expect("requeued");

    assert_eq!(requeued, 2);
    assert_eq!(
        open_jobs(root, "diarize-segment"),
        2,
        "both clips are leasable again"
    );
    // The words stand: only who said them is re-derived.
    assert_eq!(open_jobs(root, "transcribe-segment"), 0);
}

#[test]
fn rediarizing_a_session_with_no_audio_says_so() {
    let dir = tempfile::tempdir().expect("tempdir");
    let meaning = recalld::work::open_write(dir.path()).expect("meaning");
    recalld::meaning_schema::ensure(&meaning).expect("schema");
    source(&meaning, "meeting-1", "upload");
    let ingest = recalld::store::open(dir.path()).expect("ingest");

    let err = rediarize(&meaning, &ingest, "meeting-1").expect_err("nothing to redo");

    assert!(matches!(err, SessionError::NoAudio), "got {err:?}");
}

#[test]
fn rediarizing_the_household_archive_is_refused() {
    let dir = diarized_meeting("meeting-1");
    let root = dir.path();
    let meaning = recalld::work::open_write(root).expect("meaning");
    source(&meaning, "usb", "coreaudio");
    let ingest = recalld::store::open(root).expect("ingest");

    let err = rediarize(&meaning, &ingest, "usb").expect_err("must refuse");

    assert!(matches!(err, SessionError::NotAnUpload), "got {err:?}");
    assert_eq!(
        open_jobs(root, "diarize-segment"),
        0,
        "a refused guard requeues nothing"
    );
}

fn export(start: &str, text: &str, label: Option<&str>, cluster: Option<&str>) -> ExportTurn {
    ExportTurn {
        start_utc: start.to_owned(),
        text: text.to_owned(),
        speaker_label: label.map(str::to_owned),
        speaker_cluster: cluster.map(str::to_owned),
    }
}

#[test]
fn consecutive_turns_by_one_speaker_merge_into_a_single_bubble() {
    let turns = vec![
        export(
            "2026-07-03T09:51:00+00:00",
            "hello there",
            Some("Dr Smith"),
            None,
        ),
        export(
            "2026-07-03T09:51:04+00:00",
            "how are you",
            Some("Dr Smith"),
            None,
        ),
        export(
            "2026-07-03T09:51:09+00:00",
            "fine thanks",
            Some("Oskar"),
            None,
        ),
    ];

    let out = clean_transcript("meeting-1", &turns);

    assert_eq!(out.turns.len(), 2);
    assert_eq!(out.turns[0].text, "hello there how are you");
    assert_eq!(out.turns[0].speaker, "Dr Smith");
    assert_eq!(out.turns[1].text, "fine thanks");
    assert_eq!(out.speakers, vec!["Dr Smith", "Oskar"]);
}

#[test]
fn an_unnamed_voice_keeps_its_cluster_so_two_strangers_stay_apart() {
    // Two unnamed voices stay apart.
    let turns = vec![
        export(
            "2026-07-03T09:51:00+00:00",
            "first voice",
            None,
            Some("SPEAKER_00"),
        ),
        export(
            "2026-07-03T09:51:05+00:00",
            "second voice",
            None,
            Some("SPEAKER_01"),
        ),
    ];

    let out = clean_transcript("meeting-1", &turns);

    assert_eq!(out.turns.len(), 2, "two voices, two bubbles");
    assert_eq!(
        out.speakers,
        Vec::<String>::new(),
        "a cluster is not a person"
    );
}

#[test]
fn a_turn_with_neither_name_nor_cluster_reads_as_unknown() {
    let turns = vec![export(
        "2026-07-03T09:51:00+00:00",
        "who said this",
        None,
        None,
    )];

    let out = clean_transcript("meeting-1", &turns);

    assert_eq!(out.turns[0].speaker, "unknown");
}

#[test]
fn an_empty_session_exports_a_null_date_rather_than_failing() {
    let out = clean_transcript("meeting-1", &[]);

    assert_eq!(out.date, None);
    assert!(out.turns.is_empty());
    assert_eq!(out.session, "meeting-1");
}

#[test]
fn the_export_date_is_the_first_bubble_start() {
    let turns = vec![
        export("2026-07-03T09:51:00+00:00", "a", Some("Dr Smith"), None),
        export("2026-07-03T10:20:00+00:00", "b", Some("Dr Smith"), None),
    ];

    let out = clean_transcript("meeting-1", &turns);

    assert_eq!(out.date.as_deref(), Some(out.turns[0].start.as_str()));
}

// --- deleting ----------------------------------------------------------------

use recalld::sessions::delete_session;

/// The production schema, so a delete that misses a table fails.
fn delete_db() -> Connection {
    let conn = Connection::open_in_memory().expect("open");
    recalld::meaning_schema::ensure(&conn).expect("schema");
    conn
}

fn populate(conn: &Connection, source: &str, kind: &str) -> i64 {
    conn.execute(
        "INSERT INTO sources (id, name, kind) VALUES (?1, ?1, ?2)",
        (source, kind),
    )
    .expect("source");
    conn.execute(
        "INSERT INTO audio_segments (source_id, path, start_utc, end_utc, sample_rate, channels)
         VALUES (?1, ?2, '2026-07-03T09:50:00+00:00', '2026-07-03T10:20:00+00:00', 16000, 1)",
        (source, format!("/data/{source}/clip.flac")),
    )
    .expect("segment");
    let audio_id = conn.last_insert_rowid();
    conn.execute(
        "INSERT INTO transcribed_before_jobs (audio_segment_id) VALUES (?1)",
        [audio_id],
    )
    .expect("transcribed");
    audio_id
}

fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .expect("count")
}

#[test]
fn deleting_the_household_archive_is_refused_and_removes_nothing() {
    // The continuous capture cannot be deleted.
    let mut conn = delete_db();
    populate(&conn, "usb", "coreaudio");

    let err = delete_session(&mut conn, "usb", &[], &crate::stamp(NOW)).expect_err("must refuse");

    assert!(matches!(err, SessionError::NotAnUpload), "got {err:?}");
    assert_eq!(count(&conn, "sources"), 1);
    assert_eq!(count(&conn, "audio_segments"), 1);
    assert_eq!(count(&conn, "transcribed_before_jobs"), 1);
    assert_eq!(count(&conn, "deleted_segments"), 0, "not even tombstoned");
}

#[test]
fn deleting_a_meeting_removes_every_derived_row_and_returns_its_files() {
    let mut conn = delete_db();
    populate(&conn, "meeting-1", "upload");
    conn.execute_batch(
        "INSERT INTO edits (at_us, act, clip_id) VALUES (1, '{}', 7);
         INSERT INTO edits (at_us, act, source_id) VALUES (1, '{}', 'meeting-1');
         INSERT INTO rendered_lines (source_id, start_utc, end_utc, text, tier)
         VALUES ('meeting-1', 'x', 'x', 'words', 'transcribed');
         INSERT INTO rendered_clips (clip_id, inputs) VALUES (7, '-');
         INSERT INTO session_tags (source_id, tag) VALUES ('meeting-1', 'work');",
    )
    .expect("what people did, what it shows and how it is marked");

    let deleted = delete_session(
        &mut conn,
        "meeting-1",
        &[transcript::ClipId::from_stored(7)],
        &crate::stamp(NOW),
    )
    .expect("deleted");

    assert_eq!(deleted.paths(), ["/data/meeting-1/clip.flac".to_owned()]);
    for table in [
        "edits",
        "rendered_lines",
        "rendered_clips",
        "session_tags",
        "sources",
        "audio_segments",
        "transcribed_before_jobs",
    ] {
        assert_eq!(count(&conn, table), 0, "{table} still has rows");
    }
}

#[test]
fn a_deletion_is_tombstoned_so_a_later_push_cannot_resurrect_it() {
    let mut conn = delete_db();
    populate(&conn, "meeting-1", "upload");

    delete_session(&mut conn, "meeting-1", &[], &crate::stamp(NOW)).expect("deleted");

    let (source, start): (String, String) = conn
        .query_row(
            "SELECT source_id, start_utc FROM deleted_segments",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("tombstone");
    assert_eq!(source, "meeting-1");
    assert_eq!(start, "2026-07-03T09:50:00+00:00");
}

#[test]
fn deleting_one_meeting_leaves_another_untouched() {
    let mut conn = delete_db();
    populate(&conn, "meeting-1", "upload");
    populate(&conn, "meeting-2", "upload");

    delete_session(&mut conn, "meeting-1", &[], &crate::stamp(NOW)).expect("deleted");

    assert_eq!(count(&conn, "sources"), 1);
    assert_eq!(count(&conn, "transcribed_before_jobs"), 1);
    let left: String = conn
        .query_row("SELECT id FROM sources", [], |r| r.get(0))
        .expect("row");
    assert_eq!(left, "meeting-2");
}

#[test]
fn deleting_a_session_that_does_not_exist_is_a_miss_not_a_wipe() {
    let mut conn = delete_db();
    populate(&conn, "meeting-1", "upload");

    let err =
        delete_session(&mut conn, "meeting-nope", &[], &crate::stamp(NOW)).expect_err("must fail");

    assert!(matches!(err, SessionError::Missing), "got {err:?}");
    assert_eq!(count(&conn, "sources"), 1);
}

#[test]
fn a_failed_delete_leaves_the_session_whole() {
    // Atomic: a half-deleted session could not be rendered or cleaned up.
    let mut conn = delete_db();
    populate(&conn, "meeting-1", "upload");
    // Late in the delete: everything before it must come back.
    conn.execute("DROP TABLE rendered_clips", []).expect("drop");

    let failed = delete_session(&mut conn, "meeting-1", &[], &crate::stamp(NOW));

    assert!(failed.is_err());
    assert_eq!(count(&conn, "sources"), 1, "rolled back");
    assert_eq!(count(&conn, "transcribed_before_jobs"), 1);
    assert_eq!(
        count(&conn, "deleted_segments"),
        0,
        "including the tombstone"
    );
}

/// The model guessed Italian for a Dutch conversation (2026-10-03): pinning
/// the language transcribes every clip again with it, and the next lease
/// carries it to the runner.
#[test]
fn pinning_a_language_transcribes_the_session_again_and_the_lease_carries_it() {
    let dir = diarized_meeting("meeting-1");
    let root = dir.path();
    let meaning = recalld::work::open_write(root).expect("meaning");
    let ingest = recalld::store::open(root).expect("ingest");

    let requested = set_language(
        &meaning,
        &ingest,
        root,
        "meeting-1",
        Some(transcript::Language::Dutch),
    )
    .expect("pinned");

    assert_eq!(requested.queued.len(), 2);
    assert_eq!(open_jobs(root, "transcribe-segment"), 2);
    assert_eq!(
        recalld::labels_write::language_of(&meaning, "meeting-1")
            .expect("read")
            .map(transcript::Language::code),
        Some("nl")
    );
    // The list (which shows only sessions with audio) says so too.
    segment(
        &meaning,
        "meeting-1",
        "2026-07-03T09:50:00+00:00",
        "2026-07-03T09:51:00+00:00",
    );
    let listed = sessions::sessions(&meaning).expect("list");
    assert_eq!(listed.items[0].language.as_deref(), Some("nl"));

    let now = "2026-09-07T10:00:00Z".parse().expect("t");
    let mut job = recalld::queue::lease(root, now, &[Kind::TranscribeSegment])
        .expect("lease")
        .expect("a job");
    sessions::attach_language(root, &mut job).expect("attach");
    assert_eq!(job.language.as_deref(), Some("nl"));
    assert_eq!(serde_json::to_value(&job).expect("json")["language"], "nl");
}

#[test]
fn unpinning_leaves_the_language_to_the_model_again() {
    let dir = diarized_meeting("meeting-1");
    let root = dir.path();
    let meaning = recalld::work::open_write(root).expect("meaning");
    let ingest = recalld::store::open(root).expect("ingest");
    set_language(
        &meaning,
        &ingest,
        root,
        "meeting-1",
        Some(transcript::Language::English),
    )
    .expect("pin");

    set_language(&meaning, &ingest, root, "meeting-1", None).expect("unpin");

    assert_eq!(
        recalld::labels_write::language_of(&meaning, "meeting-1").expect("read"),
        None
    );
    let now = "2026-09-07T10:00:00Z".parse().expect("t");
    let mut job = recalld::queue::lease(root, now, &[Kind::TranscribeSegment])
        .expect("lease")
        .expect("a job");
    sessions::attach_language(root, &mut job).expect("attach");
    assert_eq!(job.language, None);
    assert!(
        serde_json::to_value(&job)
            .expect("json")
            .get("language")
            .is_none()
    );
}

#[test]
fn pinning_the_household_archive_is_refused() {
    let dir = diarized_meeting("meeting-1");
    let root = dir.path();
    let meaning = recalld::work::open_write(root).expect("meaning");
    source(&meaning, "usb", "coreaudio");
    let ingest = recalld::store::open(root).expect("ingest");

    let err = set_language(
        &meaning,
        &ingest,
        root,
        "usb",
        Some(transcript::Language::Dutch),
    )
    .expect_err("must refuse");

    assert!(matches!(err, SessionError::NotAnUpload), "got {err:?}");
    assert_eq!(open_jobs(root, "transcribe-segment"), 0);
}

#[test]
fn a_language_is_one_of_the_households_or_left_to_the_model() {
    assert_eq!(parse_language(None), Ok(None));
    assert_eq!(parse_language(Some("")), Ok(None));
    assert_eq!(
        parse_language(Some(" nl ")),
        Ok(Some(transcript::Language::Dutch))
    );
    assert_eq!(
        parse_language(Some("en")),
        Ok(Some(transcript::Language::English))
    );
    assert!(parse_language(Some("it")).is_err());
}

#[test]
fn a_deleted_sessions_files_leave_no_directory_behind() {
    // An upload's audio lands in the ingest plane (`ingest/<source>/`); the
    // session's own directory may hold derived files.
    let root = tempfile::tempdir().expect("tmp");
    let ingest = recalld::store::source_dir(root.path(), "meeting-1");
    let own = root.path().join("meeting-1");
    std::fs::create_dir_all(&ingest).expect("ingest dir");
    std::fs::create_dir_all(&own).expect("own dir");
    let clip = ingest.join("meeting-1-20261004T120000.wav");
    std::fs::write(&clip, b"audio").expect("clip");
    std::fs::write(own.join("derived"), b"x").expect("derived");

    let left = recalld::sessions::remove_files(
        root.path(),
        "meeting-1",
        &[clip.to_string_lossy().into_owned()],
    );

    assert!(left.is_empty(), "{left:?}");

    assert!(!ingest.exists());
    assert!(!own.exists());
}

#[test]
fn audio_a_delete_could_not_remove_is_named_and_one_already_gone_is_not() {
    // A meeting whose rows are gone but whose audio stayed must be said, not
    // left as an orphan nobody knows about.
    let root = tempfile::tempdir().expect("tmp");
    let ingest = recalld::store::source_dir(root.path(), "meeting-1");
    std::fs::create_dir_all(&ingest).expect("ingest dir");
    // A directory where the audio should be: unlinking it fails.
    let stuck = ingest.join("meeting-1-20261004T120000.wav");
    std::fs::create_dir_all(&stuck).expect("stuck");
    let gone = ingest.join("meeting-1-20261004T130000.wav");

    let left = recalld::sessions::remove_files(
        root.path(),
        "meeting-1",
        &[
            stuck.to_string_lossy().into_owned(),
            gone.to_string_lossy().into_owned(),
        ],
    );

    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0].0, stuck.to_string_lossy());
}

#[test]
fn an_ingest_directory_still_holding_audio_is_kept() {
    let root = tempfile::tempdir().expect("tmp");
    let ingest = recalld::store::source_dir(root.path(), "meeting-1");
    std::fs::create_dir_all(&ingest).expect("ingest dir");
    let other = ingest.join("meeting-1-20261004T130000.wav");
    std::fs::write(&other, b"audio").expect("other");

    let left = recalld::sessions::remove_files(root.path(), "meeting-1", &[]);

    assert!(left.is_empty(), "{left:?}");

    assert!(other.exists());
}

#[test]
fn deleting_a_session_forgets_its_words_in_the_ingest_plane_too() {
    // The words in the ingest plane's jobs go too, and every row naming the
    // session's files: one delete once left its speech rows behind.
    let dir = tempfile::tempdir().expect("tmp");
    let mut meaning = delete_db();
    populate(&meaning, "meeting-1", "upload");
    let mut ingest = recalld::store::open(dir.path()).expect("ingest");
    for (source, name) in [
        ("meeting-1", "meeting-1-20261004T120000.wav"),
        ("usb", "usb-20261004T120000.flac"),
    ] {
        recalld::store::insert(
            &ingest,
            &recalld::store::Row {
                source: SourceId::parse(source).expect("source id"),
                filename: name.into(),
                start_utc: IngestStamp::parse("2026-10-04T12:00:00Z").expect("instant"),
                bytes: 1,
                sha256: "x".into(),
                received_utc: IngestStamp::parse("2026-10-04T12:00:00Z").expect("instant"),
                sent_utc: None,
            },
        )
        .expect("segment");
        ingest
            .execute(
                "INSERT INTO jobs (kind, filename, state, created_utc, done_utc, result)
                 VALUES ('transcribe-segment', ?1, 'done', 'x', 'x', '{\"ok\":true}')",
                [name],
            )
            .expect("job");
        ingest
            .execute_batch(&format!(
                "INSERT INTO segment_speech (filename, source, speech_seconds, computed_utc)
                     VALUES ('{name}', '{source}', 1.0, 'x');
                 INSERT INTO segment_levels (filename, source, speech_db, floor_db, computed_utc)
                     VALUES ('{name}', '{source}', -20.0, -60.0, 'x');
                 INSERT INTO pass_ledger (kind, filename, outcome, decided_utc)
                     VALUES ('register-segment', '{name}', 'covered', 'x');"
            ))
            .expect("measurements");
    }

    let deleted =
        delete_session(&mut meaning, "meeting-1", &[], &crate::stamp(NOW)).expect("deleted");
    recalld::store::forget_upload(&mut ingest, &deleted).expect("forgotten");

    let left = |sql: &str| -> i64 { ingest.query_row(sql, [], |r| r.get(0)).expect("count") };
    assert_eq!(
        left("SELECT count(*) FROM jobs WHERE filename LIKE 'meeting-1%'"),
        0
    );
    assert_eq!(
        left("SELECT count(*) FROM segments WHERE source = 'meeting-1'"),
        0
    );
    assert_eq!(
        left("SELECT count(*) FROM clips WHERE source = 'meeting-1'"),
        0
    );
    for table in ["segment_speech", "segment_levels", "pass_ledger"] {
        assert_eq!(
            left(&format!(
                "SELECT count(*) FROM {table} WHERE filename LIKE 'meeting-1%'"
            )),
            0,
            "{table}"
        );
        // Household capture beside it is untouched.
        assert_eq!(
            left(&format!(
                "SELECT count(*) FROM {table} WHERE filename LIKE 'usb%'"
            )),
            1,
            "{table}"
        );
    }
    let orphans: i64 = ingest
        .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| {
            r.get(0)
        })
        .expect("check");
    assert_eq!(orphans, 0, "no row names a file that is gone");
    assert_eq!(
        left("SELECT count(*) FROM jobs WHERE filename LIKE 'usb%'"),
        1
    );
    assert_eq!(left("SELECT count(*) FROM clips WHERE source = 'usb'"), 1);
}

// --- tags --------------------------------------------------------------------

use recalld::sessions::{Tag, parse_tags, set_tags};

fn tags(raw: &[&str]) -> Vec<Tag> {
    parse_tags(&raw.iter().map(|&t| t.to_owned()).collect::<Vec<_>>()).expect("tags")
}

fn listed_tags(conn: &Connection, id: &str) -> Vec<String> {
    let out = sessions::sessions(conn).expect("list");
    out.items
        .into_iter()
        .find(|s| s.id == id)
        .expect("listed")
        .tags
}

#[test]
fn a_sessions_tags_are_listed_with_it_in_order() {
    let conn = db();
    source(&conn, "meeting-1", "upload");
    segment(
        &conn,
        "meeting-1",
        "2026-07-03T09:50:00+00:00",
        "2026-07-03T10:20:00+00:00",
    );

    set_tags(&conn, "meeting-1", &tags(&["work", "Budget review", "1:1"])).expect("tagged");

    assert_eq!(
        listed_tags(&conn, "meeting-1"),
        ["1:1", "Budget review", "work"]
    );
}

#[test]
fn tagging_again_replaces_the_tags_and_none_clears_them() {
    let conn = db();
    source(&conn, "meeting-1", "upload");
    segment(
        &conn,
        "meeting-1",
        "2026-07-03T09:50:00+00:00",
        "2026-07-03T10:20:00+00:00",
    );
    set_tags(&conn, "meeting-1", &tags(&["work", "planning"])).expect("tagged");

    set_tags(&conn, "meeting-1", &tags(&["work"])).expect("retagged");
    assert_eq!(listed_tags(&conn, "meeting-1"), ["work"]);

    set_tags(&conn, "meeting-1", &[]).expect("cleared");
    assert!(listed_tags(&conn, "meeting-1").is_empty());
}

#[test]
fn one_sessions_tags_are_not_another_sessions() {
    let conn = db();
    for id in ["meeting-1", "meeting-2"] {
        source(&conn, id, "upload");
        segment(
            &conn,
            id,
            "2026-07-03T09:50:00+00:00",
            "2026-07-03T10:20:00+00:00",
        );
    }

    set_tags(&conn, "meeting-1", &tags(&["work"])).expect("tagged");

    assert!(listed_tags(&conn, "meeting-2").is_empty());
}

#[test]
fn tagging_the_household_archive_is_refused() {
    let conn = db();
    source(&conn, "usb", "coreaudio");

    let err = set_tags(&conn, "usb", &tags(&["work"])).expect_err("must refuse");

    assert!(matches!(err, SessionError::NotAnUpload), "got {err:?}");
    assert_eq!(count(&conn, "session_tags"), 0);
}

#[test]
fn a_tag_is_trimmed_and_spelled_once_whatever_its_case() {
    let parsed = tags(&["  Work ", "work", "budget   review", "WORK"]);

    let spelled: Vec<&str> = parsed.iter().map(Tag::as_str).collect();
    assert_eq!(
        spelled,
        ["Work", "budget review"],
        "the first spelling stays"
    );
}

#[test]
fn an_empty_or_overlong_tag_is_refused_not_dropped() {
    assert!(parse_tags(&["   ".to_owned()]).is_err());
    assert!(parse_tags(&["x".repeat(Tag::MAX_CHARS + 1)]).is_err());
    assert!(parse_tags(&["x".repeat(Tag::MAX_CHARS)]).is_ok());
}
