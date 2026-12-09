//! Per-source liveness: the rules, and the `/api/sources` route on the fleet.

use chrono::{DateTime, Duration, Utc};
use recalld::sources::{
    Evidence, SourceKind, SourceRow, SourceStatus, active_window, source_statuses,
};
use std::collections::HashMap;

fn now() -> DateTime<Utc> {
    // 2026-09-10T00:00:00Z, the instant `CASES` was computed at.
    DateTime::from_timestamp(1_788_998_400, 0).expect("a real instant")
}

fn ago(seconds: i64) -> DateTime<Utc> {
    now() - Duration::seconds(seconds)
}

fn sources() -> Vec<SourceRow> {
    vec![
        SourceRow {
            id: "usb".into(),
            name: "USB mic".into(),
            kind: SourceKind::CoreAudio,
        },
        SourceRow {
            id: "pixel5".into(),
            name: "Pixel 5".into(),
            kind: SourceKind::TcpPcm,
        },
        SourceRow {
            id: "geb".into(),
            name: "geb".into(),
            kind: SourceKind::CoreAudio,
        },
    ]
}

struct Case {
    label: &'static str,
    markers: &'static [(&'static str, i64)],
    delivered: &'static [(&'static str, i64, Option<i64>)],
    on_fleet: bool,
    expect: &'static [(&'static str, bool, bool)],
}

/// Reference answers from the Python it replaced, on the same matrix.
const CASES: &[Case] = &[
    Case {
        label: "all fresh markers",
        markers: &[("usb", 3), ("pixel5", 3), ("geb", 3)],
        delivered: &[],
        on_fleet: false,
        expect: &[
            ("usb", true, true),
            ("pixel5", true, true),
            ("geb", true, true),
        ],
    },
    Case {
        label: "phone marker 6s stale",
        markers: &[("pixel5", 6)],
        delivered: &[],
        on_fleet: false,
        expect: &[
            ("usb", false, false),
            ("pixel5", false, false),
            ("geb", false, false),
        ],
    },
    Case {
        label: "phone 6s, on fleet",
        markers: &[("pixel5", 6)],
        delivered: &[],
        on_fleet: true,
        expect: &[
            ("usb", false, false),
            ("pixel5", true, true),
            ("geb", false, false),
        ],
    },
    Case {
        label: "mic 80s stale",
        markers: &[("usb", 80)],
        delivered: &[],
        on_fleet: false,
        expect: &[
            ("usb", false, false),
            ("pixel5", false, false),
            ("geb", false, false),
        ],
    },
    Case {
        label: "mic 80s, on fleet",
        markers: &[("usb", 80)],
        delivered: &[],
        on_fleet: true,
        expect: &[
            ("usb", true, true),
            ("pixel5", false, false),
            ("geb", false, false),
        ],
    },
    Case {
        label: "geb delivery only",
        markers: &[],
        delivered: &[("geb", 60, Some(60))],
        on_fleet: false,
        expect: &[
            ("usb", false, false),
            ("pixel5", false, false),
            ("geb", true, true),
        ],
    },
    Case {
        label: "geb delivered no speech",
        markers: &[],
        delivered: &[("geb", 60, None)],
        on_fleet: false,
        expect: &[
            ("usb", false, false),
            ("pixel5", false, false),
            ("geb", false, true),
        ],
    },
    Case {
        label: "geb stale delivery",
        markers: &[],
        delivered: &[("geb", 400, Some(400))],
        on_fleet: false,
        expect: &[
            ("usb", false, false),
            ("pixel5", false, false),
            ("geb", false, false),
        ],
    },
    Case {
        label: "stopped recently beats delivery",
        markers: &[("pixel5", 30)],
        delivered: &[("pixel5", 10, Some(10))],
        on_fleet: false,
        expect: &[
            ("usb", false, false),
            ("pixel5", false, false),
            ("geb", false, false),
        ],
    },
    Case {
        label: "stopped long ago, delivery wins",
        markers: &[("pixel5", 400)],
        delivered: &[("pixel5", 10, Some(10))],
        on_fleet: false,
        expect: &[
            ("usb", false, false),
            ("pixel5", true, true),
            ("geb", false, false),
        ],
    },
    Case {
        label: "marker fresh + old delivery",
        markers: &[("pixel5", 2)],
        delivered: &[("pixel5", 400, Some(400))],
        on_fleet: false,
        expect: &[
            ("usb", false, false),
            ("pixel5", true, true),
            ("geb", false, false),
        ],
    },
];

#[test]
fn every_rule_agrees_with_the_python_on_the_same_inputs() {
    for case in CASES {
        let markers: HashMap<String, DateTime<Utc>> = case
            .markers
            .iter()
            .map(|(id, off)| ((*id).to_owned(), ago(*off)))
            .collect();
        let delivered: HashMap<String, Evidence> = case
            .delivered
            .iter()
            .map(|(id, d, s)| {
                (
                    (*id).to_owned(),
                    Evidence {
                        delivered: Some(ago(*d)),
                        speech: s.map(ago),
                    },
                )
            })
            .collect();

        let got = source_statuses(&sources(), &markers, now(), case.on_fleet, &delivered);
        let by_id: HashMap<&str, &SourceStatus> =
            got.iter().map(|s| (s.source_id.as_str(), s)).collect();

        for (id, active, recording) in case.expect {
            let s = by_id
                .get(id)
                .unwrap_or_else(|| panic!("{}: no {id}", case.label));
            assert_eq!(s.active, *active, "{}: {id}.active", case.label);
            assert_eq!(s.recording, *recording, "{}: {id}.recording", case.label);
        }
    }
}

#[test]
fn the_fleet_lag_widens_every_window_by_the_report_cadence() {
    // The fleet sees markers one mirror report late, so a phone fine locally at
    // 6 s would read dead there without the widening.
    assert_eq!(
        active_window(SourceKind::TcpPcm, false),
        Duration::seconds(5)
    );
    assert_eq!(
        active_window(SourceKind::TcpPcm, true),
        Duration::seconds(12)
    );
    assert_eq!(
        active_window(SourceKind::CoreAudio, false),
        Duration::seconds(75)
    );
    assert_eq!(
        active_window(SourceKind::CoreAudio, true),
        Duration::seconds(82)
    );
}

#[test]
fn only_real_recorders_are_devices() {
    // An upload is a clip somebody sent and the room stream was built from
    // other mics; neither is a machine that can be "up".
    assert!(SourceKind::CoreAudio.is_device());
    assert!(SourceKind::TcpPcm.is_device());
    assert!(!SourceKind::Upload.is_device());
    assert!(!SourceKind::Derived.is_device());
}

#[test]
fn the_two_time_fields_take_different_pairs() {
    // lastActive is max(marker, speech); lastDelivered max(marker, delivered).
    let markers = HashMap::new();
    let delivered = HashMap::from([(
        "geb".to_owned(),
        Evidence {
            delivered: Some(ago(60)),
            speech: Some(ago(600)),
        },
    )]);
    let got = source_statuses(&sources(), &markers, now(), false, &delivered);
    let geb = got.iter().find(|s| s.source_id == "geb").expect("geb");

    assert_eq!(
        geb.last_delivered,
        Some(ago(60)),
        "delivered is the newer one"
    );
    assert_eq!(
        geb.last_active,
        Some(ago(600)),
        "active takes SPEECH, not delivery"
    );
    assert!(geb.recording, "it is shipping bytes");
    assert!(!geb.active, "but nobody has been audible for ten minutes");
}

// --- the route, on the fleet ------------------------------------------------

use recalld::sources::fleet_sources;
use rusqlite::Connection;

/// A data root with both databases and the schema the route reads.
fn root_with(sources: &[(&str, &str, &str)]) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path().to_path_buf();
    recalld::store::open(&root).expect("ingest db");
    let conn = recalld::work::open_write(&root).expect("recall db");
    recalld::meaning_schema::ensure(&conn).expect("schema");
    for (id, name, kind) in sources {
        conn.execute(
            "INSERT INTO sources (id, name, kind) VALUES (?1, ?2, ?3)",
            [id, name, kind],
        )
        .expect("source");
    }
    drop(conn);
    (dir, root)
}

fn liveness(pairs: &[(&str, DateTime<Utc>)]) -> std::collections::BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(id, when)| {
            (
                (*id).to_owned(),
                audiocore::instant::python_isoformat_utc(*when),
            )
        })
        .collect()
}

fn active_by_id(
    root: &std::path::Path,
    conn: &Connection,
    at: DateTime<Utc>,
) -> HashMap<String, bool> {
    fleet_sources(root, conn, at)
        .expect("sources")
        .items
        .into_iter()
        .map(|s| (s.id, s.active))
        .collect()
}

/// On the fleet, liveness comes from the Mac's report.
#[tokio::test]
async fn on_the_fleet_liveness_comes_from_the_macs_report() {
    let (_dir, root) = root_with(&[
        ("usb", "usb", "coreaudio"),
        ("pixel9", "Pixel 9", "tcp_pcm"),
        // An uploaded recording is a source but not a live device.
        ("meeting-x", "Meeting", "upload"),
    ]);
    let conn = recalld::work::open_write(&root).expect("db");
    let at = now();

    // Running with no liveness shipped: nothing reads live, since a running
    // agent is not proof of recording.
    recalld::capture::record_reported(&conn, at, true, None, &liveness(&[])).unwrap();
    let empty = active_by_id(&root, &conn, at);
    assert_eq!(empty.get("usb"), Some(&false));
    assert_eq!(empty.get("pixel9"), Some(&false));
    assert!(!empty.contains_key("meeting-x"), "uploads are not devices");

    // The Mac's next report ships both sources' fresh marker times.
    recalld::capture::record_reported(
        &conn,
        at,
        true,
        None,
        &liveness(&[("pixel9", at), ("usb", at)]),
    )
    .unwrap();
    let live = active_by_id(&root, &conn, at);
    assert_eq!(live.get("usb"), Some(&true));
    assert_eq!(live.get("pixel9"), Some(&true));

    // Reported off reads idle at once, despite a fresh marker inside the
    // 75 s window.
    recalld::capture::record_reported(&conn, at, false, Some("off"), &liveness(&[("usb", at)]))
        .unwrap();
    let paused = active_by_id(&root, &conn, at);
    assert_eq!(paused.get("usb"), Some(&false));
}

/// A stale report is not served as current.
#[tokio::test]
async fn a_stale_report_reads_as_nobody_live_not_as_the_last_thing_heard() {
    let (_dir, root) = root_with(&[("pixel9", "Pixel 9", "tcp_pcm")]);
    let conn = recalld::work::open_write(&root).expect("db");
    let at = now();

    recalld::capture::record_reported(&conn, at, true, None, &liveness(&[("pixel9", at)])).unwrap();
    assert_eq!(active_by_id(&root, &conn, at).get("pixel9"), Some(&true));

    // 31 s later the report itself has aged out of the 30 s gate.
    let later = at + Duration::seconds(31);
    assert_eq!(
        active_by_id(&root, &conn, later).get("pixel9"),
        Some(&false)
    );
}

/// Paused, a delivered segment still dates the last time a recorder was heard;
/// only its dot ignores it. A recorder that stopped streaming and now uploads
/// read as last heard on its final stream.
#[tokio::test]
async fn paused_a_recorders_last_heard_is_its_newest_delivered_segment() {
    let (_dir, root) = root_with(&[("geb", "geb", "tcp_pcm")]);
    let conn = recalld::work::open_write(&root).expect("db");
    let at = now();
    let streamed = at - Duration::days(90);
    let delivered = at - Duration::hours(12);
    recalld::store::insert(
        &recalld::store::open(&root).expect("ingest db"),
        &recalld::store::Row {
            source: transcript::SourceId::parse("geb").expect("source id"),
            filename: "geb-20260909T000000.flac".into(),
            start_utc: audiocore::instant::IngestStamp::parse(
                &audiocore::instant::python_isoformat_utc(delivered),
            )
            .expect("instant"),
            bytes: 1,
            sha256: "x".into(),
            received_utc: audiocore::instant::IngestStamp::parse(
                &audiocore::instant::python_isoformat_utc(delivered),
            )
            .expect("instant"),
            sent_utc: None,
        },
    )
    .expect("segment");
    recalld::capture::record_reported(
        &conn,
        at,
        false,
        Some("off"),
        &liveness(&[("geb", streamed)]),
    )
    .unwrap();

    let geb = fleet_sources(&root, &conn, at)
        .expect("sources")
        .items
        .into_iter()
        .find(|s| s.id == "geb")
        .expect("geb");
    let heard = Some(audiocore::instant::python_isoformat_utc(delivered));
    assert_eq!(geb.last_active, heard);
    assert_eq!(geb.last_delivered, heard);
    assert!(!geb.active && !geb.recording, "paused, nothing is live");
}

/// An unknown kind fails loudly rather than becoming a row nothing matches.
#[test]
fn an_unknown_source_kind_is_an_error_not_a_silent_skip() {
    let (_dir, root) = root_with(&[("odd", "Odd", "telepathy")]);
    let conn = recalld::work::open_write(&root).expect("db");

    assert!(recalld::sources::source_rows(&conn).is_err());
}

/// Through the real router: mounted, and open to the phones.
#[tokio::test]
async fn the_route_is_mounted_and_answers_without_a_session() {
    let (_dir, root) = root_with(&[("pixel9", "Pixel 9", "tcp_pcm")]);
    let conn = recalld::work::open_write(&root).expect("db");
    conn.execute("UPDATE sources SET owner = 'p' WHERE id = 'pixel9'", [])
        .expect("whose");
    recalld::capture::record_reported(
        &conn,
        chrono::Utc::now(),
        true,
        None,
        &liveness(&[("pixel9", chrono::Utc::now())]),
    )
    .unwrap();
    drop(conn);
    recalld::app::prepare(&root).expect("planes");
    let tokens =
        std::sync::Arc::new(recalld::tokens::Tokens::parse("pixel9 tok\n").expect("tokens"));

    let app = recalld::app::router(std::sync::Arc::new(recalld::app::Config {
        root: root.clone(),
        tokens: Some(tokens.clone()),
        read_token: None,
        max_body_bytes: recalld::app::DEFAULT_MAX_BODY,
        trusted_proxies: Vec::new(),
        // Not None: the browsing plane is only mounted when SSO is configured.
        webauth: Some(recalld::webauth::GateState {
            cfg: std::sync::Arc::new(recalld::webauth::Config {
                session_secret: "test-secret-not-a-real-one".into(),
                client_id: "cid".into(),
                client_secret: "csec".into(),
                nc_base_url: "https://dash.example.org".into(),
                nc_internal_url: "https://dash.example.org".into(),
                redirect_uri: "http://127.0.0.1/auth/callback".into(),
                allowed_users: std::collections::HashSet::new(),
                device_token: None,
            }),
            now: std::sync::Arc::new(|| 1_788_000_000),
            recorders: Some(std::sync::Arc::new(recalld::webauth::Recorders {
                tokens,
                root,
            })),
        }),
        sync_token: None,
        frontend: None,
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    // No session cookie, deliberately: mounted and ungated, but nobody known
    // is shown nobody's recorders.
    let (status, body) =
        crate::http::request(&addr.to_string(), "GET", "/api/sources", &[], None).await;
    assert_eq!(status, 200, "the route is mounted AND ungated: {body}");
    let parsed: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(parsed["items"].as_array().map(Vec::len), Some(0), "{body}");

    // The recorder's own token: its owner's recorders.
    let (status, body) = crate::http::request(
        &addr.to_string(),
        "GET",
        "/api/sources",
        &[("authorization", "Bearer tok")],
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");

    let parsed: serde_json::Value = serde_json::from_str(&body).expect("json");
    let items = parsed["items"].as_array().expect("items");
    assert_eq!(items.len(), 1, "one device source");
    assert_eq!(items[0]["id"], "pixel9");
    assert_eq!(items[0]["kind"], "tcp_pcm");
    assert_eq!(items[0]["active"], true);
    // The camelCase keys are the frontend's contract.
    assert!(items[0].get("lastActive").is_some());
    assert!(items[0].get("lastDelivered").is_some());
}

/// A delivered segment with measured speech, in the ingest database.
fn deliver(root: &std::path::Path, source: &str, captured: DateTime<Utc>, speech_s: f64) {
    let conn = recalld::store::open(root).expect("ingest db");
    let name = format!("{source}-{}.flac", captured.format("%Y%m%dT%H%M%S"));
    let stamp = captured.format("%Y-%m-%dT%H:%M:%SZ").to_string();
    conn.execute(
        "INSERT INTO segments (filename, source, start_utc, bytes, sha256, received_utc)
         VALUES (?1, ?2, ?3, 1, 'x', ?3)",
        rusqlite::params![name, source, stamp],
    )
    .expect("segment");
    recalld::ingest_schema::ensure(&conn).expect("speech schema");
    conn.execute(
        "INSERT INTO segment_speech (filename, source, speech_seconds, computed_utc)
         VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![name, source, speech_s, stamp],
    )
    .expect("speech");
}

/// A pause reads idle at once for every kind; audio delivered just before it
/// does not hold a dot green.
#[tokio::test]
async fn a_pause_silences_delivered_evidence_for_every_kind() {
    let (_dir, root) = root_with(&[("usb", "usb", "coreaudio"), ("geb", "geb", "tcp_pcm")]);
    let conn = recalld::work::open_write(&root).expect("db");
    let at = now();
    // Both delivered a speech-bearing segment 30 s ago, inside the window.
    deliver(&root, "usb", at - Duration::seconds(30), 12.0);
    deliver(&root, "geb", at - Duration::seconds(30), 12.0);

    // While running, that evidence proves a store-and-forward recorder.
    recalld::capture::record_reported(&conn, at, true, None, &liveness(&[])).unwrap();
    let running = active_by_id(&root, &conn, at);
    assert_eq!(
        running.get("geb"),
        Some(&true),
        "delivery proves it while running"
    );
    assert_eq!(running.get("usb"), Some(&true));

    // Off: the same evidence proves nothing.
    recalld::capture::record_reported(&conn, at, false, Some("off"), &liveness(&[])).unwrap();
    let paused = active_by_id(&root, &conn, at);
    assert_eq!(paused.get("usb"), Some(&false), "the mic is idle at once");
    assert_eq!(paused.get("geb"), Some(&false), "and so is the phone");
}

/// A store-and-forward recorder has no marker: delivery counts.
#[tokio::test]
async fn a_recorder_that_streams_to_nothing_proves_itself_by_delivering() {
    let (_dir, root) = root_with(&[("geb", "geb", "coreaudio")]);
    let conn = recalld::work::open_write(&root).expect("db");
    let at = now();
    // Running, and the Mac reports no marker for geb: it never streams.
    recalld::capture::record_reported(&conn, at, true, None, &liveness(&[])).unwrap();
    assert_eq!(active_by_id(&root, &conn, at).get("geb"), Some(&false));

    deliver(&root, "geb", at - Duration::seconds(60), 9.0);

    assert_eq!(
        active_by_id(&root, &conn, at).get("geb"),
        Some(&true),
        "a delivered speech-bearing segment is the only proof it can offer"
    );
}

/// A declared device's segments register; an undeclared one's wait.
#[test]
fn a_device_is_registered_only_once_declared() {
    use crate::fixture::Fleet;
    let fleet = Fleet::new();
    let id = transcript::SourceId::parse("oneplus6t-9").expect("id");
    let dir = recalld::store::source_dir(fleet.root(), id.as_str());
    std::fs::create_dir_all(&dir).expect("dir");
    let at = chrono::DateTime::parse_from_rfc3339("2026-10-15T08:57:00+00:00")
        .expect("stamp")
        .with_timezone(&chrono::Utc);
    let filename = "oneplus6t-9-20261015T085700.flac".to_owned();
    std::fs::copy(
        "../tests/fixtures/speech/dialogue-en.flac",
        dir.join(&filename),
    )
    .expect("a real file");
    recalld::store::insert(
        &fleet.ingest,
        &recalld::store::Row {
            source: id.clone(),
            filename,
            start_utc: audiocore::instant::IngestStamp::of(at),
            bytes: 5,
            sha256: "x".into(),
            received_utc: audiocore::instant::IngestStamp::of(at),
            sent_utc: None,
        },
    )
    .expect("segment");
    let now = crate::stamp("2026-10-15T10:00:00+00:00");
    let count = |sql: &str| -> i64 {
        fleet
            .meaning
            .query_row(sql, [], |r| r.get(0))
            .expect("count")
    };
    let pass = recalld::registrar::register_segments(
        &fleet.meaning,
        &fleet.ingest,
        fleet.root(),
        &now,
        10,
    )
    .expect("pass");
    assert_eq!(
        (pass.waiting, pass.added),
        (1, 0),
        "undeclared: the registrar waits"
    );
    assert_eq!(
        count("SELECT count(*) FROM audio_segments WHERE source_id = 'oneplus6t-9'"),
        0
    );
    let declare = |name: &str, owner: Option<&str>, rename: bool| {
        recalld::sources::declare(&fleet.meaning, &id, name, SourceKind::TcpPcm, owner, rename)
            .expect("declare")
    };
    let first = declare("OnePlus 6T 9", Some("a"), false);
    let again = declare("other name", Some("b"), false);
    assert!(first.created && !again.created && !again.renamed);
    assert_eq!(
        count(
            "SELECT count(*) FROM sources WHERE id = 'oneplus6t-9' AND name = 'OnePlus 6T 9' AND kind = 'tcp_pcm' AND owner = 'a'"
        ),
        1,
        "the first declaration stands, whose it is included"
    );
    let pass = recalld::registrar::register_segments(
        &fleet.meaning,
        &fleet.ingest,
        fleet.root(),
        &now,
        10,
    )
    .expect("pass");
    assert_eq!((pass.waiting, pass.added), (0, 1), "declared: registered");
    let relabel = declare("OnePlus 6T nine", None, true);
    assert!(!relabel.created && relabel.renamed);
    assert_eq!(
        count("SELECT count(*) FROM sources WHERE id = 'oneplus6t-9' AND name = 'OnePlus 6T nine'"),
        1,
        "--rename changes the label and nothing else"
    );
    assert_eq!(
        count("SELECT count(*) FROM audio_segments WHERE source_id = 'oneplus6t-9'"),
        1
    );
}
