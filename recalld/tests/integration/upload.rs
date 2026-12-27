//! Uploading a meeting recording.

use chrono::{DateTime, Offset as _, Utc};
use recalld::upload::{
    Media, deliver, is_supported, meeting_id, register, started_at, stored_path, suffix_of,
};
use rusqlite::Connection;
use transcript::SourceId;

fn at(iso: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(iso)
        .expect("iso")
        .with_timezone(&Utc)
}

fn london_offset_hours(at: DateTime<Utc>) -> i32 {
    let there = at.with_timezone(&chrono_tz::Europe::London);
    there.offset().fix().local_minus_utc() / 3600
}

#[test]
fn a_meeting_id_is_its_london_start_not_the_containers_utc() {
    // The pod runs UTC; the id is London time.
    let summer = at("2026-07-03T08:50:00+00:00");
    assert_eq!(
        london_offset_hours(summer),
        1,
        "BST, so the zone is doing work"
    );

    let (id, title) = meeting_id(summer);

    assert_eq!(id, "meeting-20260703-0950");
    assert_eq!(title, "Meeting 2026-07-03 09:50");
}

#[test]
fn a_winter_meeting_keeps_utc_because_london_is_utc_then() {
    let winter = at("2026-01-15T09:50:00+00:00");
    assert_eq!(london_offset_hours(winter), 0);

    let (id, _) = meeting_id(winter);

    assert_eq!(id, "meeting-20260115-0950");
}

#[test]
fn the_stored_filename_uses_the_utc_stamp_not_the_local_one() {
    // The id is local; the filename's stamp is the UTC instant.
    let started = at("2026-07-03T08:50:00+00:00");

    let path = stored_path(
        std::path::Path::new("/data"),
        "meeting-20260703-0950",
        started,
        ".mp3",
    );

    // Under `ingest/`, where the runner fetches from.
    assert_eq!(
        path,
        std::path::Path::new(
            "/data/ingest/meeting-20260703-0950/meeting-20260703-0950-20260703T085000.mp3"
        )
    );
}

#[test]
fn an_upload_is_recorded_in_the_ingest_plane_and_a_repeat_is_a_no_op() {
    // The row the queue reads: without it the session is never transcribed.
    let dir = tempfile::tempdir().expect("tempdir");
    let started = at("2026-07-03T08:50:00+00:00");
    let now = at("2026-07-03T09:00:00+00:00");
    let path = stored_path(dir.path(), "meeting-20260703-0950", started, ".mp3");
    let ingest = recalld::store::open(dir.path()).expect("ingest");

    deliver(
        &ingest,
        &SourceId::parse("meeting-20260703-0950").expect("id"),
        &path,
        started,
        11,
        "abc",
        now,
    )
    .expect("deliver");
    deliver(
        &ingest,
        &SourceId::parse("meeting-20260703-0950").expect("id"),
        &path,
        started,
        11,
        "abc",
        now,
    )
    .expect("again");

    let row = recalld::store::lookup(&ingest, "meeting-20260703-0950-20260703T085000.mp3")
        .expect("lookup")
        .expect("row");
    assert_eq!(row.source.as_str(), "meeting-20260703-0950");
    // The ingest plane's spelling, with a trailing Z.
    assert_eq!(row.start_utc.as_str(), "2026-07-03T08:50:00Z");
    assert_eq!(row.bytes, 11);
}

#[test]
fn only_containers_worth_decoding_are_accepted() {
    for good in [".mp3", ".m4a", ".flac", ".opus", ".webm"] {
        assert!(is_supported(good), "{good} should be accepted");
    }
    for bad in [".txt", ".pdf", "", ".exe"] {
        assert!(!is_supported(bad), "{bad} should be refused");
    }
}

#[test]
fn a_suffix_is_taken_case_insensitively_and_may_be_absent() {
    assert_eq!(suffix_of("hospital.MP3"), ".mp3");
    assert_eq!(suffix_of("hospital.mp3"), ".mp3");
    assert_eq!(suffix_of("noextension"), "");
    assert_eq!(suffix_of("a.b.m4a"), ".m4a");
}

#[test]
fn an_absent_start_means_now_and_a_malformed_one_is_refused() {
    let now = started_at("").expect("empty means now");
    assert!((Utc::now() - now).num_seconds().abs() < 5);

    assert!(started_at("last tuesday").is_err());
    assert_eq!(
        started_at("2026-07-03T09:50:00+01:00").expect("offset"),
        at("2026-07-03T08:50:00+00:00"),
        "an offset is honoured, not ignored"
    );
}

fn db() -> Connection {
    let conn = Connection::open_in_memory().expect("open");
    recalld::meaning_schema::ensure(&conn).expect("schema");
    conn
}

const MEDIA: Media = Media {
    duration_s: 4.5,
    sample_rate: 48000,
    channels: 1,
};

#[test]
fn a_title_the_user_chose_survives_a_re_registration() {
    // A name the user typed survives re-registration.
    let conn = db();
    register(
        &conn,
        "m",
        "Neuro-oncology clinic",
        Some("a"),
        std::path::Path::new("/data/x.mp3"),
        at("2026-07-03T08:50:00+00:00"),
        MEDIA,
    )
    .expect("first");

    register(
        &conn,
        "m",
        "Meeting 2026-07-03 09:50",
        Some("b"),
        std::path::Path::new("/data/x.mp3"),
        at("2026-07-03T08:50:00+00:00"),
        MEDIA,
    )
    .expect("again");

    let name: String = conn
        .query_row("SELECT name FROM sources WHERE id='m'", [], |r| r.get(0))
        .expect("read back");
    assert_eq!(name, "Neuro-oncology clinic");
    let owner: Option<String> = conn
        .query_row("SELECT owner FROM sources WHERE id = 'm'", [], |r| r.get(0))
        .expect("owner");
    assert_eq!(owner.as_deref(), Some("a"), "and so does whose it is");
}

#[test]
fn the_segments_span_is_the_measured_duration() {
    let conn = db();

    register(
        &conn,
        "m",
        "M",
        None,
        std::path::Path::new("/data/x.mp3"),
        at("2026-07-03T08:50:00+00:00"),
        MEDIA,
    )
    .expect("registered");

    let (start, end, rate, ch): (String, String, i64, i64) = conn
        .query_row(
            "SELECT start_utc, end_utc, sample_rate, channels FROM audio_segments",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .expect("segment");
    assert_eq!(start, "2026-07-03T08:50:00+00:00");
    assert_eq!(
        end, "2026-07-03T08:50:04.500000+00:00",
        "spelled as isoformat writes it"
    );
    assert_eq!(rate, 48000);
    assert_eq!(ch, 1);
}

#[test]
fn re_registering_the_same_segment_does_not_duplicate_it() {
    let conn = db();
    for _ in 0..3 {
        register(
            &conn,
            "m",
            "M",
            None,
            std::path::Path::new("/data/x.mp3"),
            at("2026-07-03T08:50:00+00:00"),
            MEDIA,
        )
        .expect("registered");
    }

    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM audio_segments", [], |r| r.get(0))
        .expect("count");
    assert_eq!(n, 1);
}

// --- through the router, with real audio --------------------------------------

use axum::body::Body;
use axum::http::Request;
use recalld::app::{Config, DEFAULT_MAX_BODY, router};
use recalld::webauth::{self, COOKIE_NAME, GateState, Session, make_session_cookie};
use std::sync::Arc;
use tower::ServiceExt;

fn gated(root: &std::path::Path) -> axum::Router {
    gated_for(root, &["user"], None, None)
}

/// [`gated`], admitting `allowed`, accepting `device_token`, and knowing the
/// recorders in `recorder_tokens` (`<source> <token>` lines).
fn gated_for(
    root: &std::path::Path,
    allowed: &[&str],
    device_token: Option<&str>,
    recorder_tokens: Option<&str>,
) -> axum::Router {
    recalld::app::prepare(root).expect("planes");
    let tokens =
        recorder_tokens.map(|text| Arc::new(recalld::tokens::Tokens::parse(text).expect("tokens")));
    router(Arc::new(Config {
        root: root.to_path_buf(),
        tokens: None,
        read_token: None,
        max_body_bytes: DEFAULT_MAX_BODY,
        trusted_proxies: Vec::new(),
        webauth: Some(GateState {
            cfg: Arc::new(webauth::Config {
                session_secret: SECRET.into(),
                client_id: "cid".into(),
                client_secret: "csec".into(),
                nc_base_url: "https://dash.example.org".into(),
                nc_internal_url: "https://dash.example.org".into(),
                redirect_uri: "http://127.0.0.1/auth/callback".into(),
                allowed_users: allowed.iter().map(|u| (*u).to_owned()).collect(),
                device_token: device_token.map(str::to_owned),
            }),
            now: Arc::new(|| NOW),
            recorders: tokens.map(|tokens| {
                Arc::new(webauth::Recorders {
                    tokens,
                    root: root.to_path_buf(),
                })
            }),
        }),
        sync_token: None,
        frontend: None,
    }))
}

/// A real file from ffmpeg, in `path`'s container.
fn make_flac(path: &std::path::Path, seconds: f64) -> bool {
    std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
        .arg(format!("sine=frequency=440:duration={seconds}"))
        .args(["-ar", "48000", "-ac", "1"])
        .arg(path)
        .status()
        .is_ok_and(|s| s.success())
}

fn multipart(filename: &str, bytes: &[u8], title: &str, start: &str) -> (String, Vec<u8>) {
    multipart_fields(filename, bytes, &[("title", title), ("start", start)])
}

/// The form with any text fields; an empty value is left out, as a browser does.
fn multipart_fields(filename: &str, bytes: &[u8], fields: &[(&str, &str)]) -> (String, Vec<u8>) {
    let boundary = "----recalldtestboundary";
    let mut body = Vec::new();
    for (name, value) in fields.iter().filter(|(_, v)| !v.is_empty()) {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"audio\"; \
             filename=\"{filename}\"\r\nContent-Type: audio/flac\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

const SECRET: &str = "test-secret-not-a-real-one";
const NOW: i64 = 1_788_000_000;

/// A signed-in browser's cookie: uploading is gated.
fn cookie() -> String {
    let session = Session {
        user_id: "user".into(),
        display_name: "Oskar".into(),
    };
    format!(
        "{COOKIE_NAME}={}",
        make_session_cookie(SECRET, &session, NOW).expect("sign")
    )
}

fn scratch() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let conn = Connection::open(dir.path().join("recall.sqlite")).expect("db");
    recalld::meaning_schema::ensure(&conn).expect("schema");
    recalld::store::open(dir.path()).expect("ingest db");
    dir
}

#[tokio::test]
async fn a_real_recording_uploads_and_becomes_a_session() {
    let dir = scratch();
    let clip = dir.path().join("hospital.flac");
    if !make_flac(&clip, 2.0) {
        eprintln!("skipped: no ffmpeg on this host");
        return;
    }
    let bytes = std::fs::read(&clip).expect("read");
    let (ctype, body) = multipart(
        "hospital.flac",
        &bytes,
        "Dr Lee RT",
        "2026-07-03T09:50:00+01:00",
    );

    let response = gated(dir.path())
        .oneshot(
            Request::post("/api/sessions")
                .header("content-type", ctype)
                .header("cookie", cookie())
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("call");

    assert_eq!(response.status(), 200);
    let out = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("body");
    let json: serde_json::Value = serde_json::from_slice(&out).expect("json");
    assert_eq!(json["id"], "meeting-20260703-0950", "the LONDON id");
    assert_eq!(json["title"], "Dr Lee RT");
    assert_eq!(
        json["turnCount"], 0,
        "it appears at once, before transcription"
    );
    assert_eq!(
        json.get("language"),
        Some(&serde_json::Value::Null),
        "the app's Session type has the field: null is the model's guess"
    );

    // The file is on disk, and the source is an upload.
    let conn = Connection::open(dir.path().join("recall.sqlite")).expect("db");
    let (kind, owner, path): (String, Option<String>, String) = conn
        .query_row(
            "SELECT s.kind, s.owner, a.path FROM sources s JOIN audio_segments a ON a.source_id = s.id",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("row");
    assert_eq!(kind, "upload");
    assert_eq!(owner.as_deref(), Some("user"), "the uploader's");
    assert!(
        std::path::Path::new(&path).exists(),
        "the audio is on disk at {path}"
    );
}

/// An upload with no `start` is stamped to the whole second: the turns writer
/// finds its audio row by the filename's start, and a fractional one never
/// matched.
#[tokio::test]
async fn an_upload_without_a_start_is_stored_at_the_second_its_filename_carries() {
    let dir = scratch();
    let clip = dir.path().join("meeting.flac");
    if !make_flac(&clip, 2.0) {
        eprintln!("skipped: no ffmpeg on this host");
        return;
    }
    let bytes = std::fs::read(&clip).expect("read");
    let (ctype, body) = multipart("meeting.flac", &bytes, "", "");
    let response = gated(dir.path())
        .oneshot(
            Request::post("/api/sessions")
                .header("content-type", ctype)
                .header("cookie", cookie())
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("call");
    assert_eq!(response.status(), 200);

    let conn = Connection::open(dir.path().join("recall.sqlite")).expect("db");
    let (start, path): (String, String) = conn
        .query_row("SELECT start_utc, path FROM audio_segments", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .expect("row");
    let named = audiocore::names::parse_segment_start(&path).expect("a segment name");
    assert_eq!(start, audiocore::instant::python_isoformat_utc(named));
}

async fn upload(dir: &std::path::Path, fields: &[(&str, &str)]) -> u16 {
    let clip = dir.join("meeting.flac");
    if !make_flac(&clip, 2.0) {
        return 0;
    }
    let bytes = std::fs::read(&clip).expect("read");
    let (ctype, body) = multipart_fields("meeting.flac", &bytes, fields);
    gated(dir)
        .oneshot(
            Request::post("/api/sessions")
                .header("content-type", ctype)
                .header("cookie", cookie())
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("call")
        .status()
        .as_u16()
}

#[tokio::test]
async fn a_language_chosen_at_upload_is_kept_with_the_session() {
    let dir = scratch();
    match upload(dir.path(), &[("language", "nl")]).await {
        0 => return eprintln!("skipped: no ffmpeg on this host"),
        status => assert_eq!(status, 200),
    }
    let conn = Connection::open(dir.path().join("recall.sqlite")).expect("db");
    let source: String = conn
        .query_row("SELECT id FROM sources WHERE kind = 'upload'", [], |r| {
            r.get(0)
        })
        .expect("row");
    assert_eq!(
        recalld::labels_write::language_of(&conn, &source).expect("read"),
        Some(transcript::Language::Dutch)
    );
}

#[tokio::test]
async fn a_language_outside_the_households_is_refused_before_anything_is_stored() {
    let dir = scratch();
    match upload(dir.path(), &[("language", "it")]).await {
        0 => return eprintln!("skipped: no ffmpeg on this host"),
        status => assert_eq!(status, 400),
    }
    assert!(
        !dir.path().join("recall.sqlite").exists() || {
            let conn = Connection::open(dir.path().join("recall.sqlite")).expect("db");
            conn.query_row("SELECT count(*) FROM sources", [], |r| r.get::<_, i64>(0))
                .unwrap_or(0)
                == 0
        }
    );
}

#[tokio::test]
async fn a_deleted_meeting_uploaded_again_is_gone_and_nothing_is_stored() {
    let dir = scratch();
    let start = [("start", "2026-07-03T09:50:00+01:00")];
    match upload(dir.path(), &start).await {
        0 => return eprintln!("skipped: no ffmpeg on this host"),
        status => assert_eq!(status, 200),
    }
    let deleted = gated(dir.path())
        .oneshot(
            Request::delete("/api/sessions/meeting-20260703-0950")
                .header("cookie", cookie())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("call");
    assert_eq!(deleted.status(), 200);

    assert_eq!(upload(dir.path(), &start).await, 410);

    let conn = Connection::open(dir.path().join("recall.sqlite")).expect("db");
    let rows: i64 = conn
        .query_row(
            "SELECT (SELECT count(*) FROM sources) + (SELECT count(*) FROM audio_segments)",
            [],
            |r| r.get(0),
        )
        .expect("count");
    assert_eq!(rows, 0);
    let ingest = recalld::store::open(dir.path()).expect("ingest db");
    let segments: i64 = ingest
        .query_row("SELECT count(*) FROM segments", [], |r| r.get(0))
        .expect("count");
    assert_eq!(segments, 0);
    assert!(
        !recalld::store::source_dir(dir.path(), "meeting-20260703-0950").exists(),
        "no file written"
    );
}

#[test]
fn a_start_is_kept_to_the_second() {
    assert_eq!(
        started_at("2026-07-03T09:50:00.250+01:00").expect("fraction"),
        at("2026-07-03T08:50:00+00:00")
    );
    assert_eq!(started_at("").expect("now").timestamp_subsec_nanos(), 0);
}

#[tokio::test]
async fn a_file_that_is_not_audio_is_refused_and_leaves_nothing_behind() {
    // Passes the suffix gate, fails the probe, and is not left on disk.
    let dir = scratch();
    let (ctype, body) = multipart("hospital.flac", b"this is not audio at all", "", "");

    let response = gated(dir.path())
        .oneshot(
            Request::post("/api/sessions")
                .header("content-type", ctype)
                .header("cookie", cookie())
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("call");

    assert_eq!(response.status(), 400);
    let conn = Connection::open(dir.path().join("recall.sqlite")).expect("db");
    let sources: i64 = conn
        .query_row("SELECT COUNT(*) FROM sources", [], |r| r.get(0))
        .expect("count");
    assert_eq!(sources, 0, "no half-made session");
    let stray: Vec<_> = std::fs::read_dir(dir.path())
        .expect("readdir")
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir() && e.file_name().to_string_lossy().starts_with("meeting-"))
        .flat_map(|e| {
            std::fs::read_dir(e.path())
                .expect("readdir")
                .filter_map(Result::ok)
        })
        .collect();
    assert!(
        stray.is_empty(),
        "the unreadable file must not be left for the worker"
    );
}

#[tokio::test]
async fn an_unsupported_container_is_refused_before_it_is_written() {
    let dir = scratch();
    let (ctype, body) = multipart("notes.txt", b"hello", "", "");

    let response = gated(dir.path())
        .oneshot(
            Request::post("/api/sessions")
                .header("content-type", ctype)
                .header("cookie", cookie())
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("call");

    assert_eq!(response.status(), 400);
}

// --- the autumn clock change ------------------------------------------------

/// When the clocks go back, 01:00-02:00 local happens twice; one id for both
/// would merge two recordings:
///
///     2026-10-25T00:30:00Z  ->  local 01:30 BST
///     2026-10-25T01:30:00Z  ->  local 01:30 GMT
#[test]
fn the_two_local_half_past_ones_on_the_autumn_change_are_different_meetings() {
    let first = "2026-10-25T00:30:00Z".parse().expect("first");
    let second = "2026-10-25T01:30:00Z".parse().expect("second");

    let (id_a, title_a) = meeting_id(first);
    let (id_b, title_b) = meeting_id(second);

    assert_ne!(id_a, id_b, "an hour apart must not be one meeting");
    assert_ne!(title_a, title_b, "two sessions must not read identically");
}

/// Only the repeat is marked.
#[test]
fn the_first_pass_through_the_repeated_hour_keeps_the_plain_id() {
    let first = "2026-10-25T00:30:00Z".parse().expect("first");

    let (id, title) = meeting_id(first);

    assert_eq!(id, "meeting-20261025-0130");
    assert_eq!(title, "Meeting 2026-10-25 01:30");
}

/// The repeat carries its zone, which tells the two apart in a list.
#[test]
fn the_second_pass_is_marked_with_the_zone_it_happened_in() {
    let second = "2026-10-25T01:30:00Z".parse().expect("second");

    let (id, title) = meeting_id(second);

    assert!(id.starts_with("meeting-20261025-0130"), "{id}");
    assert!(id.ends_with("-gmt"), "the repeat is marked: {id}");
    assert!(title.contains("GMT"), "{title}");
}

/// A re-upload lands on the same id.
#[test]
fn the_same_instant_always_derives_the_same_id() {
    let at = "2026-10-25T01:30:00Z".parse().expect("at");

    assert_eq!(meeting_id(at), meeting_id(at));
}

/// The spring edge gets no marker: no id repeats.
#[test]
fn the_spring_change_needs_no_marker_because_no_id_repeats() {
    for utc in [
        "2026-03-29T00:30:00Z",
        "2026-03-29T01:30:00Z",
        "2026-03-29T02:30:00Z",
    ] {
        let (id, _) = meeting_id(utc.parse().expect("utc"));
        assert!(!id.ends_with("-gmt"), "{utc} was marked: {id}");
    }
}

/// An ordinary winter meeting, also in GMT, is not marked.
#[test]
fn an_ordinary_gmt_meeting_is_not_marked() {
    let (id, title) = meeting_id("2026-12-01T01:30:00Z".parse().expect("winter"));

    assert_eq!(
        id, "meeting-20261201-0130",
        "only the AMBIGUOUS hour is marked"
    );
    assert_eq!(title, "Meeting 2026-12-01 01:30");
}

/// End to end through derive, place and register: two uploads in the repeated
/// hour stay two sources, two directories and two segments.
#[test]
fn two_uploads_in_the_repeated_hour_stay_two_sessions_with_two_files() {
    let conn = db();
    let root = std::path::Path::new("/data");
    let first = at("2026-10-25T00:30:00+00:00");
    let second = at("2026-10-25T01:30:00+00:00");

    let mut paths = Vec::new();
    for started in [first, second] {
        let (id, title) = meeting_id(started);
        let path = stored_path(root, &id, started, ".mp3");
        register(&conn, &id, &title, None, &path, started, MEDIA).expect("registered");
        paths.push(path);
    }

    let sources: i64 = conn
        .query_row(
            "SELECT count(*) FROM sources WHERE kind='upload'",
            [],
            |r| r.get(0),
        )
        .expect("count sources");
    assert_eq!(sources, 2, "an hour apart is two meetings, not one");

    // The directory is the source id, so a shared id means a shared directory.
    let dirs: std::collections::BTreeSet<_> =
        paths.iter().map(|p| p.parent().expect("dir")).collect();
    assert_eq!(
        dirs.len(),
        2,
        "each meeting owns its own directory: {paths:?}"
    );

    // And neither session ends up holding the other's audio.
    for (id, want) in [
        ("meeting-20261025-0130", 1_i64),
        ("meeting-20261025-0130-gmt", 1_i64),
    ] {
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM audio_segments WHERE source_id = ?1",
                [id],
                |r| r.get(0),
            )
            .expect("count segments");
        assert_eq!(n, want, "{id} should hold exactly its own recording");
    }
}

#[test]
fn an_accepted_container_can_also_be_fetched_back() {
    // What may be uploaded must also be servable by `/ingest/v1/blob`.
    for suffix in recalld::upload::AUDIO_SUFFIXES {
        let ext = suffix.trim_start_matches('.');
        assert!(
            audiocore::names::Extension::parse(ext).is_some(),
            "{suffix} is accepted for upload but cannot be fetched back"
        );
    }
}

#[tokio::test]
async fn a_recording_over_two_megabytes_is_accepted() {
    // axum's default limit is 2 MB; a meeting is tens of MB, on the browsing
    // plane.
    let dir = scratch();
    let clip = dir.path().join("hospital.wav");
    if !make_flac(&clip, 40.0) {
        eprintln!("skipped: no ffmpeg on this host");
        return;
    }
    let bytes = std::fs::read(&clip).expect("read");
    assert!(
        bytes.len() > 2 * 1024 * 1024,
        "the fixture must exceed 2 MB"
    );
    let (ctype, body) = multipart("hospital.wav", &bytes, "", "2026-07-03T09:50:00+01:00");

    let response = gated(dir.path())
        .oneshot(
            Request::post("/api/sessions")
                .header("content-type", ctype)
                .header("cookie", cookie())
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("call");

    let status = response.status();
    let out = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("body");
    assert_eq!(
        status,
        200,
        "a {} byte upload: {}",
        bytes.len(),
        String::from_utf8_lossy(&out)
    );
}

/// The phones' shared device token names no person: with one person allowed it
/// speaks for them, so a phone's meeting is theirs; with several it speaks for
/// nobody, and an upload that would belong to nobody is refused.
#[tokio::test]
async fn a_device_token_upload_is_the_one_persons_and_refused_among_several() {
    let send = |app: axum::Router, bytes: Vec<u8>| async move {
        let (ctype, body) = multipart("phone.flac", &bytes, "", "2026-07-03T09:50:00+01:00");
        app.oneshot(
            Request::post("/api/sessions")
                .header("content-type", ctype)
                .header("authorization", "Bearer device-secret")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("call")
        .status()
    };
    let dir = scratch();
    let clip = dir.path().join("phone.flac");
    if !make_flac(&clip, 2.0) {
        eprintln!("skipped: no ffmpeg on this host");
        return;
    }
    let bytes = std::fs::read(&clip).expect("read");

    let one = send(
        gated_for(dir.path(), &["user"], Some("device-secret"), None),
        bytes.clone(),
    )
    .await;
    assert_eq!(one, 200);
    let owner: Option<String> = Connection::open(dir.path().join("recall.sqlite"))
        .expect("db")
        .query_row("SELECT owner FROM sources WHERE kind = 'upload'", [], |r| {
            r.get(0)
        })
        .expect("the session");
    assert_eq!(owner.as_deref(), Some("user"));

    let several = scratch();
    let two = send(
        gated_for(several.path(), &["a", "b"], Some("device-secret"), None),
        bytes,
    )
    .await;
    assert_eq!(two, 403, "nobody's session would be nobody's to see");
}

/// A phone's meeting, sent with the phone's own token and no cookie, is the
/// phone's owner's, however many people may sign in.
#[tokio::test]
async fn a_recorders_upload_is_its_owners() {
    let dir = scratch();
    let clip = dir.path().join("phone.flac");
    if !make_flac(&clip, 2.0) {
        eprintln!("skipped: no ffmpeg on this host");
        return;
    }
    Connection::open(dir.path().join("recall.sqlite"))
        .expect("db")
        .execute(
            "INSERT INTO sources (id, name, kind, owner) VALUES ('phone-a', 'Phone', 'tcp_pcm', 'a')",
            [],
        )
        .expect("the phone");
    let bytes = std::fs::read(&clip).expect("read");
    let (ctype, body) = multipart("phone.flac", &bytes, "", "2026-07-03T09:50:00+01:00");
    let app = gated_for(dir.path(), &["a", "b"], None, Some("phone-a token-a\n"));

    let status = app
        .oneshot(
            Request::post("/api/sessions")
                .header("content-type", ctype)
                .header("authorization", "Bearer token-a")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("call")
        .status();

    assert_eq!(status, 200);
    let owner: Option<String> = Connection::open(dir.path().join("recall.sqlite"))
        .expect("db")
        .query_row("SELECT owner FROM sources WHERE kind = 'upload'", [], |r| {
            r.get(0)
        })
        .expect("the session");
    assert_eq!(owner.as_deref(), Some("a"));
}

/// A 401 tells a phone's owner to sign in again; a 500 is tried again later. A
/// database that cannot say whose recorder this is, is the second.
#[tokio::test]
async fn a_recorder_whose_owner_cannot_be_read_is_not_refused() {
    let dir = scratch();
    let app = gated_for(dir.path(), &["a", "b"], None, Some("phone-a token-a\n"));
    let ask = |token: &str| {
        let request = Request::post("/api/sessions")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        let app = app.clone();
        async move { app.oneshot(request).await.expect("call").status() }
    };
    assert_eq!(ask("token-a").await, 401, "a recorder nobody has claimed");

    for file in ["recall.sqlite", "recall.sqlite-wal", "recall.sqlite-shm"] {
        let _ = std::fs::remove_file(dir.path().join(file));
    }
    std::fs::write(dir.path().join("recall.sqlite"), [7_u8; 4096]).expect("break it");
    assert_eq!(ask("token-a").await, 500);
    assert_eq!(ask("no-such-token").await, 401, "which asks no database");
}

/// A phone's meeting can carry its owner's tags, by id: each is added to the
/// session, and an upload again adds, never takes one away that was set since.
#[tokio::test]
async fn an_uploads_tags_are_added_to_its_session() {
    let dir = scratch();
    let clip = dir.path().join("phone.flac");
    if !make_flac(&clip, 2.0) {
        eprintln!("skipped: no ffmpeg on this host");
        return;
    }
    let bytes = std::fs::read(&clip).expect("read");
    let start = "2026-07-03T09:50:00+01:00";
    let app = gated(dir.path());
    Connection::open(dir.path().join("recall.sqlite"))
        .expect("db")
        .execute_batch(
            "INSERT INTO tags (id, owner, name, color) VALUES
                 (1, 'user', 'work', '1f883d'), (2, 'user', 'planning', 'd73a4a'),
                 (3, 'user', 'budget', '0969da');",
        )
        .expect("the uploader's tags");
    let send = |tags: &'static [&'static str]| {
        let mut fields = vec![("start", start)];
        fields.extend(tags.iter().map(|t| ("tag", *t)));
        let (ctype, body) = multipart_fields("phone.flac", &bytes, &fields);
        let app = app.clone();
        async move {
            let response = app
                .oneshot(
                    Request::post("/api/sessions")
                        .header("content-type", ctype)
                        .header("cookie", cookie())
                        .body(Body::from(body))
                        .unwrap(),
                )
                .await
                .expect("call");
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
                .await
                .expect("body");
            (status, String::from_utf8_lossy(&bytes).into_owned())
        }
    };
    let tags = || -> Vec<String> {
        let conn = Connection::open(dir.path().join("recall.sqlite")).expect("db");
        let mut stmt = conn
            .prepare(
                "SELECT t.name FROM session_tags s JOIN tags t ON t.id = s.tag_id ORDER BY t.name",
            )
            .expect("prepare");
        stmt.query_map([], |r| r.get(0))
            .expect("rows")
            .map(Result::unwrap)
            .collect()
    };

    let (status, text) = send(&["1", " 2 "]).await;
    assert_eq!(status, 200, "{text}");
    assert!(
        text.contains("\"planning\""),
        "the answer carries them: {text}"
    );
    assert_eq!(tags(), ["planning", "work"]);

    Connection::open(dir.path().join("recall.sqlite"))
        .expect("db")
        .execute(
            "INSERT INTO session_tags SELECT source_id, 3 FROM session_tags LIMIT 1",
            [],
        )
        .expect("tagged on the web since");
    let (status, _) = send(&["1"]).await;
    assert_eq!(status, 200);
    assert_eq!(tags(), ["budget", "planning", "work"]);

    let (status, _) = send(&["work"]).await;
    assert_eq!(status, 400, "a tag is sent by its id");
}

/// The shared device token uploads and nothing more: it reads no tags.
#[tokio::test]
async fn the_shared_device_token_reads_no_tags() {
    let dir = scratch();
    let app = gated_for(dir.path(), &["user"], Some("shared"), None);

    let status = app
        .oneshot(
            Request::get("/api/tags")
                .header("authorization", "Bearer shared")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("call")
        .status();

    assert_eq!(status, 401);
}

/// Upload `bytes`, recorded from `start`, as `user`: the status, and the new
/// session's id.
async fn send(dir: &std::path::Path, user: &str, start: &str, bytes: &[u8]) -> (u16, String) {
    let session = Session {
        user_id: user.into(),
        display_name: user.into(),
    };
    let signed = make_session_cookie(SECRET, &session, NOW).expect("sign");
    let (ctype, body) = multipart("meeting.flac", bytes, "", start);
    let response = gated_for(dir, &["p", "m"], None, None)
        .oneshot(
            Request::post("/api/sessions")
                .header("content-type", ctype)
                .header("cookie", format!("{COOKIE_NAME}={signed}"))
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("call");
    let status = response.status().as_u16();
    let out = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("body");
    let id = serde_json::from_slice::<serde_json::Value>(&out).map_or_else(
        |_| String::new(),
        |json| json["id"].as_str().unwrap_or("").to_owned(),
    );
    (status, id)
}

/// Two recordings, of two and three seconds; `None` without ffmpeg.
fn recordings(dir: &std::path::Path) -> Option<[Vec<u8>; 2]> {
    let (a, b) = (dir.join("a.flac"), dir.join("b.flac"));
    if !make_flac(&a, 2.0) || !make_flac(&b, 3.0) {
        eprintln!("skipped: no ffmpeg on this host");
        return None;
    }
    Some([a, b].map(|path| std::fs::read(path).expect("read")))
}

/// Session, owner and stored bytes of every upload.
fn stored(dir: &std::path::Path) -> Vec<(String, String, Vec<u8>)> {
    let conn = Connection::open(dir.join("recall.sqlite")).expect("db");
    let mut stmt = conn
        .prepare(
            "SELECT s.id, s.owner, a.path FROM sources s
             JOIN audio_segments a ON a.source_id = s.id ORDER BY s.id, a.start_utc",
        )
        .expect("prep");
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?)))
        .expect("query")
        .map(|row| {
            let (id, owner, path) = row.expect("row");
            (id, owner, std::fs::read(path).expect("the stored file"))
        })
        .collect()
}

const START: &str = "2026-07-03T09:50:10+01:00";

/// It used to write over the first one's audio, and answer 200.
#[tokio::test]
async fn a_different_recording_of_the_same_second_gets_a_session_of_its_own() {
    let dir = scratch();
    let Some([first, second]) = recordings(dir.path()) else {
        return;
    };

    let one = send(dir.path(), "p", START, &first).await;
    let two = send(dir.path(), "p", START, &second).await;

    assert_eq!(one, (200, "meeting-20260703-0950".to_owned()));
    assert_eq!(two, (200, "meeting-20260703-0950-2".to_owned()));
    let kept = stored(dir.path());
    assert_eq!(kept.len(), 2);
    assert!(
        kept[0].2 == first && kept[1].2 == second,
        "each its own audio"
    );
    let queued: i64 = recalld::store::open(dir.path())
        .expect("ingest")
        .query_row("SELECT count(*) FROM segments", [], |r| r.get(0))
        .expect("count");
    assert_eq!(queued, 2, "and each is there to transcribe");
}

/// A phone that did not hear the answer sends it again.
#[tokio::test]
async fn the_same_recording_sent_again_is_the_same_session() {
    let dir = scratch();
    let Some([recording, _]) = recordings(dir.path()) else {
        return;
    };

    let once = send(dir.path(), "p", START, &recording).await;
    let again = send(dir.path(), "p", START, &recording).await;

    assert_eq!(once, (200, "meeting-20260703-0950".to_owned()));
    assert_eq!(again, once);
    assert_eq!(stored(dir.path()).len(), 1);
}

/// It used to delete the first one's audio on its way out.
#[tokio::test]
async fn a_file_that_is_not_audio_leaves_the_recording_of_its_second_alone() {
    let dir = scratch();
    let Some([recording, _]) = recordings(dir.path()) else {
        return;
    };
    send(dir.path(), "p", START, &recording).await;

    let (status, _) = send(dir.path(), "p", START, b"this is not audio at all").await;

    assert_eq!(status, 400);
    let kept = stored(dir.path());
    assert!(kept.len() == 1 && kept[0].2 == recording);
    let scratch = std::fs::read_dir(dir.path().join("ingest/.tmp")).expect("scratch");
    assert_eq!(scratch.count(), 0, "and nothing of itself");
}

/// The second used to land in the first person's session, where its uploader
/// could not see it.
#[tokio::test]
async fn two_people_recording_in_one_minute_each_get_their_own_session() {
    let dir = scratch();
    let Some([hers, his]) = recordings(dir.path()) else {
        return;
    };

    let one = send(dir.path(), "m", "2026-07-03T09:50:10+01:00", &hers).await;
    let two = send(dir.path(), "p", "2026-07-03T09:50:40+01:00", &his).await;
    // Stopped and started within the minute: the same person's one session.
    let more = send(dir.path(), "p", "2026-07-03T09:50:55+01:00", &hers).await;

    assert_eq!(one, (200, "meeting-20260703-0950".to_owned()));
    assert_eq!(two, (200, "meeting-20260703-0950-2".to_owned()));
    assert_eq!(more, two);
    let whose: Vec<(String, String)> = stored(dir.path())
        .into_iter()
        .map(|(id, owner, _)| (id, owner))
        .collect();
    let pair = |id: &str, owner: &str| (id.to_owned(), owner.to_owned());
    assert_eq!(
        whose,
        [
            pair("meeting-20260703-0950", "m"),
            pair("meeting-20260703-0950-2", "p"),
            pair("meeting-20260703-0950-2", "p"),
        ]
    );
}
