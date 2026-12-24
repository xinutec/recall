//! Delivery: is the server's copy keeping up, and did anything collide?
//!
//! Compares the segment files on disk with audiod's `upload-state.sqlite`. A
//! backlog is graded by its oldest file, since uploads run oldest first. A
//! conflict (409: the server holds different bytes under the name) warns:
//! nothing is lost, but a person has to look.

use crate::capture::minutes;
use crate::check::{Check, Verdict, check};
use chrono::{DateTime, Duration, Utc};
use std::collections::BTreeSet;
use std::path::Path;

const OPEN_GRACE_MINUTES: i64 = 3;
const WARN_MINUTES: i64 = 30;
const _: () = assert!(OPEN_GRACE_MINUTES < WARN_MINUTES);
const FAIL_HOURS: i64 = 6;
const CONFLICTS_NAMED: usize = 3;

/// The backlog's check, and what stands in for it when there is no knowing.
const COMPLETE: &str = "delivery complete";

/// The filenames the uploader has handled (conflicts and minutes deleted on
/// the server included), and the conflicts.
fn uploader_state(state: &Path) -> rusqlite::Result<(BTreeSet<String>, Vec<String>)> {
    let conn = rusqlite::Connection::open_with_flags(
        state,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )?;
    let mut handled: BTreeSet<String> = conn
        .prepare("SELECT filename FROM uploads")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<_>>()?;
    let conflicts: Vec<String> = conn
        .prepare("SELECT filename FROM conflicts ORDER BY filename")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<_>>()?;
    handled.extend(conflicts.iter().cloned());
    let gone = conn
        .prepare("SELECT filename FROM gone")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    handled.extend(gone);
    Ok((handled, conflicts))
}

/// The mtimes of the closed segments the uploader has not handled. Each
/// source's newest file is skipped within the grace: it may still be written.
fn undelivered(out: &Path, handled: &BTreeSet<String>, now: DateTime<Utc>) -> Vec<DateTime<Utc>> {
    let grace = Duration::minutes(OPEN_GRACE_MINUTES);
    let mut backlog = Vec::new();
    let Ok(entries) = std::fs::read_dir(out) else {
        return backlog;
    };
    let mut source_dirs: Vec<_> = entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.path())
        .collect();
    source_dirs.sort();

    for dir in source_dirs {
        let source = dir
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let Ok(files) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut names: Vec<String> = files
            .flatten()
            // The entry's own type, not a stat of every file the archive keeps.
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| audiocore::names::parse(&source, name).is_ok_and(|n| n.ext.recorded()))
            .collect();
        if names.is_empty() {
            continue;
        }
        // Within a source, names sort by their UTC start.
        names.sort();
        let newest = dir.join(names.last().expect("names is non-empty"));
        if let Ok(mtime) = newest.metadata().and_then(|m| m.modified())
            && now - DateTime::<Utc>::from(mtime) < grace
        {
            names.pop();
        }
        for name in names {
            if handled.contains(&name) {
                continue;
            }
            if let Ok(mtime) = dir.join(&name).metadata().and_then(|m| m.modified()) {
                backlog.push(DateTime::<Utc>::from(mtime));
            }
        }
    }
    backlog
}

/// None where the uploader has never run (no state file).
pub fn delivery_checks(out: &Path, now: DateTime<Utc>) -> Vec<Check> {
    let state = out.join("upload-state.sqlite");
    if !state.exists() {
        return Vec::new();
    }
    let (handled, conflicts) = match uploader_state(&state) {
        Ok(read) => read,
        Err(err) => {
            let observed = format!("upload-state.sqlite cannot be read: {err}");
            let expected = "the uploader's state readable".to_owned();
            return vec![check("sync", COMPLETE, Verdict::Fail, observed, expected).build()];
        }
    };
    let backlog = undelivered(out, &handled, now);

    let oldest_age = backlog
        .iter()
        .map(|mtime| now - *mtime)
        .max()
        .unwrap_or_else(Duration::zero);
    let verdict = if oldest_age >= Duration::hours(FAIL_HOURS) {
        Verdict::Fail
    } else if oldest_age >= Duration::minutes(WARN_MINUTES) {
        Verdict::Warn
    } else {
        Verdict::Pass
    };

    let named = conflicts
        .iter()
        .take(CONFLICTS_NAMED)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ")
        + if conflicts.len() > CONFLICTS_NAMED {
            "…"
        } else {
            ""
        };

    vec![
        check(
            "sync",
            COMPLETE,
            verdict,
            if backlog.is_empty() {
                "every closed segment delivered and verified".to_owned()
            } else {
                format!(
                    "{} closed segment(s) undelivered, oldest {:.0}m",
                    backlog.len(),
                    minutes(oldest_age)
                )
            },
            format!("oldest undelivered < {WARN_MINUTES}m"),
        )
        .trend(backlog.len() as f64, "segments")
        .build(),
        check(
            "sync",
            "no delivery conflicts",
            if conflicts.is_empty() {
                Verdict::Pass
            } else {
                Verdict::Warn
            },
            if conflicts.is_empty() {
                "no name held by different bytes".to_owned()
            } else {
                format!("{} conflict(s) journaled: {named}", conflicts.len())
            },
            "0 conflicts",
        )
        .trend(conflicts.len() as f64, "conflicts")
        .build(),
    ]
}
