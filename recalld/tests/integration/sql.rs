//! Every declared statement against the schema it names (`recalld::sql`).

use recalld::sql::{ALL, Db};

/// Both databases as production opens and migrates them.
fn migrated(dir: &std::path::Path) -> (rusqlite::Connection, rusqlite::Connection) {
    let ingest = recalld::store::open(dir).expect("ingest");
    let meaning = recalld::work::open_write(dir).expect("meaning");
    recalld::meaning_schema::ensure(&meaning).expect("migrate");
    (meaning, ingest)
}

#[test]
fn every_statement_prepares_against_the_migrated_schema() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (meaning, ingest) = migrated(dir.path());
    let mut refused = Vec::new();
    let mut checked = 0;
    for (module, statements) in ALL {
        for sql in *statements {
            let conn = match sql.db() {
                Db::Meaning => &meaning,
                Db::Ingest => &ingest,
            };
            checked += 1;
            if let Err(err) = sql.prepare(conn) {
                let head = sql.text().split_whitespace().take(8).collect::<Vec<_>>();
                refused.push(format!("{module}: {err} — {}", head.join(" ")));
            }
        }
    }
    assert!(refused.is_empty(), "{}", refused.join("\n"));
    assert!(checked > 100, "only {checked} statements declared");
}

/// A module whose block is missing from `ALL` would go unchecked.
#[test]
fn every_module_with_statements_is_in_the_registry() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut declaring = Vec::new();
    for entry in std::fs::read_dir(&src).expect("src") {
        let path = entry.expect("entry").path();
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        if text.contains("crate::statements! {") {
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            declaring.push(stem.to_owned());
        }
    }
    declaring.sort();
    let mut listed: Vec<String> = ALL.iter().map(|(m, _)| (*m).to_owned()).collect();
    listed.sort();
    assert_eq!(declaring, listed);
}

/// A `Sql` built by hand would run without being in any block.
#[test]
fn a_statement_is_built_only_by_the_macro() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut offenders = Vec::new();
    for entry in std::fs::read_dir(&src).expect("src") {
        let path = entry.expect("entry").path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        if name != "sql.rs" && text.contains("Sql::declared") {
            offenders.push(name.to_owned());
        }
    }
    assert!(offenders.is_empty(), "{offenders:?}");
}

/// Rendering a clip reads its old rows for their ids, on every refresh of every
/// clip: by the index, never a scan of every rendered line.
#[test]
fn reading_a_clips_rendered_rows_does_not_scan_the_view() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (meaning, _ingest) = migrated(dir.path());
    let rows = ALL
        .iter()
        .filter(|(module, _)| *module == "view")
        .flat_map(|(_, statements)| statements.iter())
        .find(|sql| {
            sql.text()
                .contains("FROM rendered_lines WHERE clip_id = ?1")
        })
        .expect("the view's per-clip read");
    let mut plan = meaning
        .prepare(&format!("EXPLAIN QUERY PLAN {}", rows.text()))
        .expect("plan");
    let steps: Vec<String> = plan
        .query_map([0], |r| r.get::<_, String>(3))
        .expect("steps")
        .collect::<Result<_, _>>()
        .expect("read");
    assert!(
        !steps.iter().any(|s| s.starts_with("SCAN rendered_lines")),
        "{steps:?}"
    );
}

/// The view's pass lists finished jobs every 30 s from an index alone. A job's
/// row holds its result, up to tens of KB, so reading rows reads a page per job:
/// 12 s a pass on Isis's disk, and the disk busy most of the time.
#[test]
fn listing_finished_jobs_reads_an_index_not_their_results() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (_meaning, ingest) = migrated(dir.path());
    let versions = ALL
        .iter()
        .filter(|(module, _)| *module == "view")
        .flat_map(|(_, statements)| statements.iter())
        .find(|sql| sql.text().contains("FROM jobs"))
        .expect("the view's list of finished jobs");
    let mut plan = ingest
        .prepare(&format!("EXPLAIN QUERY PLAN {}", versions.text()))
        .expect("plan");
    let steps: Vec<String> = plan
        .query_map(["a", "b", "c"], |r| r.get::<_, String>(3))
        .expect("steps")
        .collect::<Result<_, _>>()
        .expect("read");
    assert!(
        steps.iter().all(|s| s.contains("USING COVERING INDEX")),
        "{steps:?}"
    );
}

/// A recorder's liveness is two index lookups, never a pass over every
/// segment: the phones ask every 1.5 s, and a pass read 13,000 pages.
#[test]
fn a_recorders_liveness_reads_its_newest_segments_only() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (_meaning, ingest) = migrated(dir.path());
    let liveness = ALL
        .iter()
        .filter(|(module, _)| *module == "speech")
        .flat_map(|(_, statements)| statements.iter())
        .find(|sql| sql.text().contains("source = ?1"))
        .expect("one recorder's liveness");
    let mut plan = ingest
        .prepare(&format!("EXPLAIN QUERY PLAN {}", liveness.text()))
        .expect("plan");
    let steps: Vec<String> = plan
        .query_map(["usb"], |r| r.get::<_, String>(3))
        .expect("steps")
        .collect::<Result<_, _>>()
        .expect("read");
    assert!(
        !steps
            .iter()
            .any(|s| s.starts_with("SCAN") && s != "SCAN CONSTANT ROW"),
        "{steps:?}"
    );
}

/// A clip's identity is mapped in one place: only `clips` reads or writes the
/// table, so no other module can join recordings by a filename or path of its
/// own.
#[test]
fn only_clips_touches_the_clips_table() {
    let names_clips = |text: &str| {
        let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
        text.match_indices("clips").any(|(at, _)| {
            !text[..at].ends_with(ident) && !text[at + "clips".len()..].starts_with(ident)
        })
    };
    let offenders: Vec<String> = ALL
        .iter()
        .filter(|(module, _)| *module != "clips")
        .flat_map(|(module, statements)| {
            statements
                .iter()
                .filter(|sql| names_clips(sql.text()))
                .map(move |sql| format!("{module}: {}", sql.text()))
        })
        .collect();
    assert!(offenders.is_empty(), "{}", offenders.join("\n"));
}

/// Taking a recording's extension off to match it is `clips::stem`'s job: a
/// second copy of the rule is a second idea of which files are one recording.
#[test]
fn only_clips_strips_an_extension_to_match_a_recording() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut offenders = Vec::new();
    for entry in std::fs::read_dir(&src).expect("src") {
        let path = entry.expect("entry").path();
        if path.file_name().and_then(|n| n.to_str()) == Some("clips.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        for (n, line) in text.lines().enumerate() {
            if line.contains("rsplit_once('.')") || line.contains("fn stem(") {
                offenders.push(format!("{}:{}: {}", path.display(), n + 1, line.trim()));
            }
        }
    }
    assert!(offenders.is_empty(), "{}", offenders.join("\n"));
}
