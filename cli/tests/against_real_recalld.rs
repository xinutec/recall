//! `recall-cli` against the real recalld router, sign-in gate on: with it off,
//! these would pass while the shipped CLI could not read a turn. Only the
//! archive's contents are fake, inserted into a temporary database.

use cli::api::{Api, LineId};
use cli::render;
use recalld::app::{Config as ServerConfig, router};
use std::path::Path;
use std::sync::Arc;

const SECRET: &str = "test-session-secret";

/// The base URL of a gated recalld serving `root`.
fn serve(root: &Path) -> String {
    let webauth = recalld::webauth::GateState {
        cfg: Arc::new(recalld::webauth::Config {
            session_secret: SECRET.to_owned(),
            client_id: "id".to_owned(),
            client_secret: "secret".to_owned(),
            nc_base_url: "http://nextcloud.invalid".to_owned(),
            nc_internal_url: "http://nextcloud.invalid".to_owned(),
            redirect_uri: "http://recall.invalid/auth/callback".to_owned(),
            // Empty means any authenticated user.
            allowed_users: ["user".to_owned()].into(),
            device_token: None,
        }),
        now: Arc::new(|| 1_700_000_000),
        recorders: None,
    };
    let config = Arc::new(ServerConfig {
        root: root.to_owned(),
        tokens: None,
        read_token: None,
        max_body_bytes: 16 * 1024 * 1024,
        trusted_proxies: Vec::new(),
        webauth: Some(webauth),
        sync_token: None,
        frontend: None,
    });
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind");
            tx.send(listener.local_addr().expect("addr")).expect("send");
            axum::serve(listener, router(config)).await.expect("serve");
        });
    });
    format!("http://{}", rx.recv().expect("addr"))
}

/// A cookie minted as the OAuth callback mints one.
fn session() -> String {
    recalld::webauth::make_session_cookie(
        SECRET,
        &recalld::webauth::Session {
            user_id: "user".to_owned(),
            display_name: "Oskar".to_owned(),
        },
        1_700_000_000,
    )
    .expect("cookie")
}

/// The clip every fixture transcribes.
const CLIP: &str = "usb-20260910T120000.flac";

/// A count as seconds' arithmetic wants it.
fn n(count: usize) -> f64 {
    f64::from(u32::try_from(count).expect("a fixture's count"))
}

/// One model segment, `start..end` seconds into the clip, words evenly spread.
fn segment(start: f64, end: f64, text: &str) -> String {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let step = (end - start) / n(tokens.len());
    let words: Vec<String> = tokens
        .iter()
        .enumerate()
        .map(|(i, t)| {
            format!(
                r#"{{"start":{},"end":{},"word":" {t}","probability":0.42}}"#,
                start + step * n(i),
                start + step * n(i + 1)
            )
        })
        .collect();
    format!(
        r#"{{"start":{start},"end":{end},"text":" {text}","words":[{}]}}"#,
        words.join(",")
    )
}

/// Production's schemas and one usb clip transcribed as `texts`, a sentence
/// every ten seconds, rendered. Returns the lines' ids in order.
fn archive_lines(root: &Path, texts: &[&str]) -> Vec<i64> {
    let meaning = rusqlite::Connection::open(root.join("recall.sqlite")).expect("db");
    recalld::meaning_schema::ensure(&meaning).expect("schema");
    let ingest = recalld::store::open(root).expect("ingest");
    meaning
        .execute(
            "INSERT INTO sources (id, name, kind, owner) VALUES ('usb', 'USB mic', 'coreaudio', 'user')",
            [],
        )
        .expect("source");
    meaning
        .execute(
            "INSERT INTO audio_segments (source_id, path, start_utc, end_utc, sample_rate, channels)
             VALUES ('usb', ?1, '2026-09-10T12:00:00+00:00', '2026-09-10T12:01:00+00:00', 16000, 1)",
            [root.join("ingest/usb").join(CLIP).to_string_lossy()],
        )
        .expect("audio row");
    ingest
        .execute(
            "INSERT INTO segments (source, filename, start_utc, bytes, sha256, received_utc)
             VALUES ('usb', ?1, '2026-09-10T12:00:00Z', 1, 'x', '2026-09-10T12:00:00Z')",
            [CLIP],
        )
        .expect("segment");
    let segments: Vec<String> = texts
        .iter()
        .enumerate()
        .map(|(i, t)| segment(n(i) * 10.0, n(i) * 10.0 + 4.0, t))
        .collect();
    ingest
        .execute(
            "INSERT INTO jobs (kind, filename, state, created_utc, done_utc, result)
             VALUES ('transcribe-segment', ?1, 'done', '2026-09-10T12:01:00Z', '2026-09-10T12:02:00Z', ?2)",
            (
                CLIP,
                format!(
                    r#"{{"ok":true,"result":{{"language":"en","segments":[{}]}}}}"#,
                    segments.join(",")
                ),
            ),
        )
        .expect("transcription");
    recalld::view::refresh(&meaning, &ingest, root, false).expect("render");
    meaning
        .prepare("SELECT id FROM rendered_lines WHERE hidden_reason IS NULL ORDER BY start_utc")
        .expect("prepare")
        .query_map([], |r| r.get(0))
        .expect("query")
        .collect::<rusqlite::Result<_>>()
        .expect("ids")
}

/// One line; its name or guess set on the shown row, as the read routes read
/// it.
fn archive(root: &Path, text: &str, speaker: Option<&str>, guess: Option<(&str, f64)>) -> LineId {
    let id = archive_lines(root, &[text])[0];
    let conn = rusqlite::Connection::open(root.join("recall.sqlite")).expect("db");
    conn.execute(
        "UPDATE rendered_lines SET speaker_label = ?2, speaker_guess = ?3, speaker_score = ?4,
                speaker_cluster = 'SPEAKER_01'
         WHERE id = ?1",
        rusqlite::params![id, speaker, guess.map(|(n, _)| n), guess.map(|(_, s)| s)],
    )
    .expect("speaker");
    LineId(id)
}

#[test]
fn without_a_session_the_archive_is_refused_and_the_message_says_what_to_do() {
    let dir = tempfile::tempdir().expect("tempdir");
    archive(dir.path(), "marmalade on the windowsill", None, None);
    let api = Api::new(&serve(dir.path()), None);

    let err = api.search("marmalade", 10).expect_err("must refuse");
    let said = err.to_string();
    assert!(said.contains("not signed in"), "got: {said}");
    assert!(said.contains("recall_session"), "got: {said}");
}

#[test]
fn a_rejected_session_is_reported_as_rejected_not_as_missing() {
    let dir = tempfile::tempdir().expect("tempdir");
    archive(dir.path(), "marmalade on the windowsill", None, None);
    let api = Api::new(&serve(dir.path()), Some("not-a-real-token".to_owned()));

    let said = api
        .search("marmalade", 10)
        .expect_err("must refuse")
        .to_string();
    assert!(said.contains("session rejected"), "got: {said}");
}

#[test]
fn a_search_with_a_session_finds_the_turn_and_renders_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    archive(dir.path(), "marmalade on the windowsill", None, None);
    let api = Api::new(&serve(dir.path()), Some(session()));

    let hits = api.search("marmalade", 10).expect("search");
    assert_eq!(hits.len(), 1, "one turn matches");
    let line = render::hit(&hits[0]);
    assert!(line.contains("marmalade on the windowsill"), "got: {line}");
    assert!(line.contains("[en]"), "the language is shown: {line}");
    assert!(line.contains("(usb)"), "the source is shown: {line}");
}

/// recalld puts the guess and its score where the rendering looks.
#[test]
fn an_unconfirmed_guess_arrives_with_its_score_and_is_shown_as_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    archive(
        dir.path(),
        "marmalade on the windowsill",
        None,
        Some(("Oskar", 0.76)),
    );
    let api = Api::new(&serve(dir.path()), Some(session()));

    let hits = api.search("marmalade", 10).expect("search");
    assert_eq!(render::attribution(&hits[0]), "Oskar ~76%");
    assert_eq!(render::who(&hits[0]), "SPEAKER_01");
}

#[test]
fn a_confirmed_name_reaches_both_renderings() {
    let dir = tempfile::tempdir().expect("tempdir");
    archive(
        dir.path(),
        "marmalade on the windowsill",
        Some("Oskar"),
        None,
    );
    let api = Api::new(&serve(dir.path()), Some(session()));

    let hits = api.search("marmalade", 10).expect("search");
    assert_eq!(render::attribution(&hits[0]), "Oskar");
    assert_eq!(render::who(&hits[0]), "Oskar");
}

#[test]
fn a_turn_can_be_fetched_by_id_and_dumped() {
    let dir = tempfile::tempdir().expect("tempdir");
    let id = archive(dir.path(), "marmalade on the windowsill", None, None);
    let api = Api::new(&serve(dir.path()), Some(session()));

    let turns = api.transcripts(&[id]).expect("transcripts");
    assert_eq!(turns.len(), 1);
    let dump = render::details(&turns);
    assert!(dump.contains("status   : visible"), "got:\n{dump}");
    assert!(dump.contains("src=usb"), "got:\n{dump}");
}

#[test]
fn the_timeline_answers_with_the_newest_turns() {
    let dir = tempfile::tempdir().expect("tempdir");
    archive(dir.path(), "marmalade on the windowsill", None, None);
    let api = Api::new(&serve(dir.path()), Some(session()));

    let page = api.timeline(10, None).expect("timeline");
    assert_eq!(page.items.len(), 1);
    assert!(!page.has_more);
}

/// The fixture turn is scored 0.42, under the review threshold.
#[test]
fn the_review_queue_surfaces_a_low_confidence_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    archive(dir.path(), "marmalade on the windowsill", None, None);
    let api = Api::new(&serve(dir.path()), Some(session()));

    let turns = api.review(10).expect("review");
    assert_eq!(turns.len(), 1);
}

#[test]
fn a_correction_shows_on_the_line_it_corrected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let id = archive(dir.path(), "marmalade on the windowsill", None, None);
    let api = Api::new(&serve(dir.path()), Some(session()));

    let new_id = api
        .correct(id, "marmalade on the window sill")
        .expect("correct");
    assert_eq!(new_id, id, "the line keeps its id");

    let turns = api.transcripts(&[id]).expect("transcripts");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].text, "marmalade on the window sill");
    let dump = render::details(&turns);
    assert!(!dump.contains("superseded"), "got:\n{dump}");
}

#[test]
fn nobody_spoke_hides_the_turn_once_and_undo_shows_it_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let id = archive(dir.path(), "Thank you.", None, None);
    let api = Api::new(&serve(dir.path()), Some(session()));

    assert_eq!(
        api.search("Thank", 10).expect("search").len(),
        1,
        "found before"
    );
    api.no_speech(id).expect("no speech");
    assert!(
        api.search("Thank", 10).expect("search").is_empty(),
        "a hidden turn is not found"
    );
    assert!(api.no_speech(id).is_err(), "already hidden");

    api.undo_no_speech(id).expect("undo");
    assert_eq!(
        api.search("Thank", 10).expect("search").len(),
        1,
        "shown again"
    );
}

#[test]
fn capture_and_sources_answer_without_a_session() {
    let dir = tempfile::tempdir().expect("tempdir");
    archive(dir.path(), "marmalade on the windowsill", None, None);
    let api = Api::new(&serve(dir.path()), None);

    api.capture().expect("capture answers unauthenticated");
    api.sources().expect("sources answers unauthenticated");
}

/// The query string is encoded by hand (`api::urlencode`).
#[test]
fn a_multi_word_search_term_survives_the_query_string() {
    let dir = tempfile::tempdir().expect("tempdir");
    archive(dir.path(), "marmalade on the windowsill", None, None);
    let api = Api::new(&serve(dir.path()), Some(session()));

    let hits = api.search("marmalade windowsill", 10).expect("search");
    assert_eq!(hits.len(), 1, "both words matched the same turn");
}

#[test]
fn a_multi_byte_search_term_survives_the_query_string() {
    let dir = tempfile::tempdir().expect("tempdir");
    archive(dir.path(), "koffie in het café", None, None);
    let api = Api::new(&serve(dir.path()), Some(session()));

    let hits = api.search("café", 10).expect("search");
    assert_eq!(hits.len(), 1, "an accented term reached the server intact");
}

/// Make `usb` an upload, which `/api/sessions` lists.
fn as_upload_session(root: &std::path::Path, title: &str) {
    let conn = rusqlite::Connection::open(root.join("recall.sqlite")).expect("db");
    conn.execute(
        "UPDATE sources SET kind = 'upload', name = ?1 WHERE id = 'usb'",
        [title],
    )
    .expect("upload kind");
}

#[test]
fn an_uploaded_session_is_listed_with_its_turn_count() {
    let dir = tempfile::tempdir().expect("tempdir");
    archive(
        dir.path(),
        "marmalade on the windowsill",
        Some("Oskar"),
        None,
    );
    as_upload_session(dir.path(), "Tuesday call");
    let api = Api::new(&serve(dir.path()), Some(session()));

    let items = api.sessions().expect("sessions");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "usb");
    assert_eq!(items[0].title, "Tuesday call");
    assert_eq!(items[0].turn_count, 1);
    assert_eq!(items[0].speakers, vec!["Oskar".to_owned()]);

    let rendered = render::sessions(&items);
    assert!(
        rendered.contains("Tuesday call") || rendered.contains("usb"),
        "got: {rendered}"
    );
    assert!(rendered.contains("1 turns"), "got: {rendered}");
}

#[test]
fn a_tagged_session_lists_and_prints_its_tags() {
    let dir = tempfile::tempdir().expect("tempdir");
    archive(dir.path(), "marmalade on the windowsill", None, None);
    as_upload_session(dir.path(), "Tuesday call");
    let api = Api::new(&serve(dir.path()), Some(session()));

    let work = api.create_tag("work", "#1F883D", "").expect("work");
    let planning = api
        .create_tag(" Planning ", "d73a4a", "quarterly")
        .expect("planning");
    assert_eq!(work.color, "1f883d");

    api.set_tags("usb", &[work.id, planning.id])
        .expect("tagged");

    let items = api.sessions().expect("sessions");
    let names: Vec<&str> = items[0].tags.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Planning", "work"], "trimmed and in order");
    let rendered = render::sessions(&items);
    assert!(rendered.ends_with("[Planning, work]"), "got: {rendered}");
    let listed = render::tags(&api.tags().expect("tags"));
    assert!(
        listed.contains("#d73a4a     1 sessions  quarterly"),
        "got: {listed}"
    );
}

#[test]
fn a_session_does_not_list_a_guessed_speaker_as_a_participant() {
    let dir = tempfile::tempdir().expect("tempdir");
    archive(
        dir.path(),
        "marmalade on the windowsill",
        None,
        Some(("Oskar", 0.95)),
    );
    as_upload_session(dir.path(), "Tuesday call");
    let api = Api::new(&serve(dir.path()), Some(session()));

    let items = api.sessions().expect("sessions");
    assert_eq!(
        items[0].speakers,
        vec!["unknown".to_owned()],
        "a 0.95 guess is still nobody's confirmed name"
    );
}

#[test]
fn a_session_transcript_reads_through_with_its_speaker() {
    let dir = tempfile::tempdir().expect("tempdir");
    archive(
        dir.path(),
        "marmalade on the windowsill",
        Some("Oskar"),
        None,
    );
    as_upload_session(dir.path(), "Tuesday call");
    let api = Api::new(&serve(dir.path()), Some(session()));

    let export = api.session_transcript("usb").expect("transcript");
    assert_eq!(export.session, "usb");
    assert_eq!(export.turns.len(), 1);
    assert_eq!(export.turns[0].speaker, "Oskar");

    let rendered = render::export(&export);
    assert!(
        rendered.contains("Oskar: marmalade on the windowsill"),
        "got:\n{rendered}"
    );
}

#[test]
fn a_days_conversations_come_back_folded_and_numbered() {
    let dir = tempfile::tempdir().expect("tempdir");
    archive(dir.path(), "marmalade on the windowsill", None, None);
    let api = Api::new(&serve(dir.path()), Some(session()));

    let found = api
        .conversations(
            "2026-09-10T00:00:00+00:00",
            "2026-09-11T00:00:00+00:00",
            300.0,
            200,
        )
        .expect("conversations");
    assert_eq!(found.items.len(), 1);
    assert_eq!(found.items[0].turn_count, 1);

    let listed = render::conversations("2026-09-10", &found.items);
    assert!(listed.contains("1 conversation(s)"), "got:\n{listed}");
    assert!(listed.starts_with("# 2026-09-10"), "got:\n{listed}");

    let read = render::conversation("2026-09-10 · conversation 1", &found.items[0]);
    assert!(read.contains("marmalade on the windowsill"), "got:\n{read}");
}

/// Ignoring it would serve the newest page of the whole archive.
#[test]
fn a_malformed_day_window_is_refused_rather_than_ignored() {
    let dir = tempfile::tempdir().expect("tempdir");
    archive(dir.path(), "marmalade on the windowsill", None, None);
    let api = Api::new(&serve(dir.path()), Some(session()));

    let err = api
        .conversations("not-a-date", "2026-09-11T00:00:00+00:00", 300.0, 200)
        .expect_err("must refuse");
    assert!(err.to_string().contains("400"), "got: {err}");
}

#[test]
fn a_correction_can_be_made_by_a_unique_substring_rather_than_an_id() {
    let dir = tempfile::tempdir().expect("tempdir");
    let id = archive(dir.path(), "marmalade on the windowsill", None, None);
    let api = Api::new(&serve(dir.path()), Some(session()));

    let turns = api.source_turns("usb", 1000).expect("source turns");
    let found: Vec<_> = turns
        .iter()
        .filter(|t| t.text.contains("windowsill"))
        .collect();
    assert_eq!(found.len(), 1, "one turn holds the phrase");
    assert_eq!(found[0].id, id);

    let corrected = found[0].text.replace("windowsill", "window sill");
    api.correct(found[0].id, &corrected).expect("correct");
    assert_eq!(
        api.transcripts(&[id]).expect("read back")[0].text,
        corrected
    );
}

#[test]
fn a_substring_in_two_turns_is_ambiguous_and_must_not_be_guessed_at() {
    let dir = tempfile::tempdir().expect("tempdir");
    archive_lines(
        dir.path(),
        &["marmalade on the windowsill.", "more marmalade please."],
    );
    let api = Api::new(&serve(dir.path()), Some(session()));

    let turns = api.source_turns("usb", 1000).expect("source turns");
    let ambiguous: Vec<_> = turns
        .iter()
        .filter(|t| t.text.contains("marmalade"))
        .collect();
    assert_eq!(ambiguous.len(), 2, "both turns hold it — the CLI must skip");
}

/// Including turns another mic's version won.
#[test]
fn every_turn_of_a_source_is_visible_to_a_correction_not_only_the_spine() {
    let dir = tempfile::tempdir().expect("tempdir");
    let ids = archive_lines(
        dir.path(),
        &["marmalade on the windowsill.", "and the kettle is on."],
    );
    let (first, second) = (ids[0], ids[1]);
    let api = Api::new(&serve(dir.path()), Some(session()));

    let ids: Vec<i64> = api
        .source_turns("usb", 1000)
        .expect("source turns")
        .iter()
        .map(|t| t.id.0)
        .collect();
    assert!(
        ids.contains(&first) && ids.contains(&second),
        "got: {ids:?}"
    );
}

#[test]
fn a_retranscription_is_queued_by_name_and_one_still_waiting_can_be_cancelled() {
    let dir = tempfile::tempdir().expect("tempdir");
    archive(dir.path(), "old words", None, None);
    let api = Api::new(&serve(dir.path()), Some(session()));
    assert!(
        api.retranscribe_candidates(1.0)
            .expect("candidates")
            .is_empty(),
        "a result with no loop lost nothing"
    );

    let asked = api
        .retranscribe(&[
            "usb-20260910T120000.flac".to_owned(),
            "usb-20260910T120100.flac".to_owned(),
        ])
        .expect("retranscribe");
    assert_eq!(asked.queued, ["usb-20260910T120000.flac"]);
    assert_eq!(
        asked.skipped,
        ["usb-20260910T120100.flac"],
        "never transcribed"
    );
    assert_eq!(
        api.undo_retranscribe("usb-20260910T120000.flac")
            .expect("undo"),
        "cancelled"
    );
    assert!(
        api.undo_retranscribe("usb-20260910T120000.flac").is_err(),
        "nothing left to take back"
    );
}

#[test]
fn the_cli_batches_to_the_servers_limit() {
    assert_eq!(
        cli::api::RETRANSCRIBE_BATCH,
        recalld::retranscribe::MAX_PER_REQUEST
    );
}

#[test]
fn a_retranscription_needs_a_session() {
    let dir = tempfile::tempdir().expect("tempdir");
    archive(dir.path(), "old words", None, None);
    let api = Api::new(&serve(dir.path()), None);
    assert!(api.retranscribe(&["x".to_owned()]).is_err());
}
