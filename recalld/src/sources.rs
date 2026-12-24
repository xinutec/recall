//! Which recorders are measurably recording right now.
//!
//! A source's liveness marker is refreshed by the ingest pump while a phone
//! streams real signal, and by the capture watchdog while the mic's segments
//! decode to real audio: a phone streaming silence reads idle. The fleet sees
//! markers only through the Mac's ~5 s report, hence wider windows here.

use chrono::{DateTime, Duration, Utc};
use rusqlite::Connection;
use std::collections::HashMap;

crate::statements! {
    SOURCES: Meaning =
        "SELECT id, name, kind FROM sources ORDER BY id";
    DECLARE: Meaning =
        "INSERT INTO sources (id, name, kind, owner) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(id) DO NOTHING";
    RELABEL: Meaning = "UPDATE sources SET name = ?2 WHERE id = ?1 AND name <> ?2";
}

/// What `declare` found: the row made, or the one already there.
#[derive(Debug, serde::Serialize)]
pub struct Declared {
    pub id: transcript::SourceId,
    pub name: String,
    pub kind: &'static str,
    pub created: bool,
    /// An existing row given the name, asked for with `rename`.
    pub renamed: bool,
}

/// Give a capture device its `sources` row: the operator's declaration of its
/// kind (`recalld declare-source`), which the registrar waits for before it
/// registers the device's segments. A row already there is left as it is,
/// name and owner included, unless `rename`: display names are otherwise the
/// web UI's. `owner` is the sign-in user whose recordings these are.
///
/// # Errors
/// If the database refuses.
pub fn declare(
    meaning: &Connection,
    id: &transcript::SourceId,
    name: &str,
    kind: SourceKind,
    owner: Option<&str>,
    rename: bool,
) -> rusqlite::Result<Declared> {
    let created = DECLARE.execute(meaning, (id.as_str(), name, kind, owner))? == 1;
    let renamed = !created && rename && RELABEL.execute(meaning, (id.as_str(), name))? == 1;
    Ok(Declared {
        id: id.clone(),
        name: name.to_owned(),
        kind: kind.as_str(),
        created,
        renamed,
    })
}

/// How a source's PCM stream is produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceKind {
    CoreAudio,
    TcpPcm,
    Upload,
    /// A stream built rather than recorded (the retired room stream). Not a
    /// device: measuring it would double-count the mic whose audio it carries.
    Derived,
}

impl SourceKind {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw {
            "coreaudio" => Self::CoreAudio,
            "tcp_pcm" => Self::TcpPcm,
            "upload" => Self::Upload,
            "derived" => Self::Derived,
            _ => return None,
        })
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CoreAudio => "coreaudio",
            Self::TcpPcm => "tcp_pcm",
            Self::Upload => "upload",
            Self::Derived => "derived",
        }
    }

    /// A recorder whose up-or-down state is a real question.
    #[must_use]
    pub fn is_device(self) -> bool {
        !matches!(self, Self::Upload | Self::Derived)
    }
}

impl rusqlite::types::ToSql for SourceKind {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        Ok(self.as_str().into())
    }
}

impl rusqlite::types::FromSql for SourceKind {
    fn column_result(value: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> {
        let stored = value.as_str()?;
        Self::parse(stored).ok_or_else(|| {
            rusqlite::types::FromSqlError::Other(format!("no source kind {stored:?}").into())
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRow {
    pub id: String,
    pub name: String,
    pub kind: SourceKind,
}

/// What a recorder's deliveries prove.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Evidence {
    /// Newest segment sent: is it running.
    pub delivered: Option<DateTime<Utc>>,
    /// Newest segment with possible speech: is a voice captured audibly.
    pub speech: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceStatus {
    pub source_id: String,
    pub name: String,
    pub kind: SourceKind,
    pub last_active: Option<DateTime<Utc>>,
    /// The consent signal: a voice is being captured audibly. Off in a silent
    /// room.
    pub active: bool,
    /// Bytes arriving, whatever is on them.
    pub recording: bool,
    pub last_delivered: Option<DateTime<Utc>>,
}

/// A streamed phone's marker is refreshed sub-second while signal flows.
fn active_within() -> Duration {
    Duration::seconds(5)
}
/// The watchdog refreshes the mic's marker every 30 s: two missable polls plus
/// margin.
fn watchdog_active_within() -> Duration {
    Duration::seconds(75)
}
/// The Mac's ~5 s report.
fn fleet_report_lag() -> Duration {
    Duration::seconds(7)
}
/// A store-and-forward recorder proves itself by delivering a segment: up to
/// 60 s to close, 60 s to the upload timer, plus transfer.
fn delivered_active_within() -> Duration {
    Duration::minutes(5)
}

/// How fresh `kind`'s marker must be to call the source recording.
#[must_use]
pub fn active_window(kind: SourceKind, on_fleet: bool) -> Duration {
    let base = if kind == SourceKind::TcpPcm {
        active_within()
    } else {
        watchdog_active_within()
    };
    base + if on_fleet {
        fleet_report_lag()
    } else {
        Duration::zero()
    }
}

/// Combine registered sources with their last activity. Both times are capture
/// times: a backlog arriving hours late proves nothing about now.
#[must_use]
pub fn source_statuses<S: std::hash::BuildHasher, T: std::hash::BuildHasher>(
    sources: &[SourceRow],
    last_active: &HashMap<String, DateTime<Utc>, S>,
    now: DateTime<Utc>,
    on_fleet: bool,
    delivered: &HashMap<String, Evidence, T>,
) -> Vec<SourceStatus> {
    sources
        .iter()
        .map(|row| {
            let seen = last_active.get(&row.id).copied();
            let window = active_window(row.kind, on_fleet);
            let marker_fresh = seen.is_some_and(|t| now - t < window);
            // A marker gone stale recently is a deliberate stop; without this a
            // stopped phone stays green for the delivery window. A recorder that
            // never streams has a marker hours stale.
            let stopped_recently =
                seen.is_some_and(|t| !marker_fresh && now - t < delivered_active_within());
            let fresh = |when: Option<DateTime<Utc>>| {
                !stopped_recently && when.is_some_and(|t| now - t < delivered_active_within())
            };

            let evidence = delivered.get(&row.id).copied().unwrap_or_default();
            let shipped = evidence.delivered;
            let heard = evidence.speech;
            SourceStatus {
                source_id: row.id.clone(),
                name: row.name.clone(),
                kind: row.kind,
                last_active: [seen, heard].into_iter().flatten().max(),
                // The marker is refreshed only above the silence floor.
                active: marker_fresh || fresh(heard),
                recording: marker_fresh || fresh(shipped),
                last_delivered: [seen, shipped].into_iter().flatten().max(),
            }
        })
        .collect()
}

/// Registered sources. An unknown kind is an error, not a silent mismatch.
pub fn source_rows(conn: &Connection) -> rusqlite::Result<Vec<SourceRow>> {
    let mut stmt = SOURCES.prepare(conn)?;
    let rows = stmt.query_map([], |r| {
        let raw: String = r.get(2)?;
        let kind = SourceKind::parse(&raw).ok_or_else(|| {
            rusqlite::Error::FromSqlConversionFailure(
                2,
                rusqlite::types::Type::Text,
                format!("unknown source kind {raw:?}").into(),
            )
        })?;
        Ok(SourceRow {
            id: r.get(0)?,
            name: r.get(1)?,
            kind,
        })
    })?;
    rows.collect()
}

/// The delivered-segment evidence of `rows`. An unreadable ingest plane gives
/// none, and says so in the log: the markers alone are still correct.
fn delivered_evidence(root: &std::path::Path, rows: &[SourceRow]) -> HashMap<String, Evidence> {
    let sources: Vec<transcript::SourceId> = rows
        .iter()
        .filter_map(|row| transcript::SourceId::parse(&row.id))
        .collect();
    let read =
        crate::store::open(root).and_then(|conn| crate::speech::liveness_of(&conn, &sources));
    read.inspect_err(
        |err| tracing::warn!(%err, "the sources are listed without what they delivered"),
    )
    .unwrap_or_default()
    .into_iter()
    .map(|l| {
        (
            l.source.as_str().to_owned(),
            Evidence {
                delivered: Some(l.delivered.utc()),
                speech: l.speech.map(|s| s.utc()),
            },
        )
    })
    .collect()
}

/// One row of `GET /api/sources`.
#[derive(Debug, serde::Serialize, PartialEq, Eq)]
pub struct SourceOut {
    pub id: String,
    pub name: String,
    pub kind: &'static str,
    pub active: bool,
    #[serde(rename = "lastActive")]
    pub last_active: Option<String>,
    /// See [`SourceStatus`].
    pub recording: bool,
    #[serde(rename = "lastDelivered")]
    pub last_delivered: Option<String>,
}

#[derive(Debug, serde::Serialize, PartialEq, Eq)]
pub struct SourcesOut {
    pub items: Vec<SourceOut>,
}

/// `GET /api/sources`'s answer. While capture is paused the dots ignore
/// delivered audio; the last-heard times still count it.
pub fn fleet_sources(
    root: &std::path::Path,
    conn: &Connection,
    now: DateTime<Utc>,
) -> rusqlite::Result<SourcesOut> {
    let rows: Vec<SourceRow> = source_rows(conn)?
        .into_iter()
        .filter(|r| r.kind.is_device())
        .collect();
    let running = crate::capture::fleet_capture_state(conn, now)?.running;
    let reported = crate::capture::reported_source_liveness(conn, now)?.unwrap_or_default();

    let delivered = delivered_evidence(root, &rows);
    let markers: HashMap<String, DateTime<Utc>> = rows
        .iter()
        .filter_map(|row| reported.get(&row.id).map(|when| (row.id.clone(), *when)))
        .collect();
    // The dots ignore the mic's marker while paused, since its ~75 s window
    // would show a pause one poll late, and all delivered audio, which would
    // keep a dot green. The times are facts and keep both.
    let live_markers: HashMap<String, DateTime<Utc>> = rows
        .iter()
        .filter(|row| running || row.kind == SourceKind::TcpPcm)
        .filter_map(|row| markers.get(&row.id).map(|when| (row.id.clone(), *when)))
        .collect();
    let live_delivered = if running {
        delivered.clone()
    } else {
        HashMap::new()
    };

    let dots = source_statuses(&rows, &live_markers, now, true, &live_delivered);
    let times = source_statuses(&rows, &markers, now, true, &delivered);
    Ok(SourcesOut {
        items: dots
            .into_iter()
            .zip(times)
            .map(|(dot, time)| SourceOut {
                id: dot.source_id,
                name: dot.name,
                kind: dot.kind.as_str(),
                active: dot.active,
                last_active: time
                    .last_active
                    .map(audiocore::instant::python_isoformat_utc),
                recording: dot.recording,
                last_delivered: time
                    .last_delivered
                    .map(audiocore::instant::python_isoformat_utc),
            })
            .collect(),
    })
}

/// `GET /api/sources`: per-recorder liveness. Uploads are not devices.
/// The asker's own recorders: a signed-in person's, or a recorder's owner's.
pub async fn sources_route(
    axum::extract::State(st): axum::extract::State<std::sync::Arc<crate::reads::State>>,
    asked: crate::webauth::Asked,
) -> axum::response::Response {
    let viewer = crate::webauth::viewer(asked);
    // Nobody known (no session, no recorder's token): nobody's recorders.
    if viewer.is_none() {
        return axum::response::IntoResponse::into_response(axum::Json(SourcesOut {
            items: Vec::new(),
        }));
    }
    let root = st.root.clone();
    crate::route::json("sources", move || {
        let mut out = fleet_sources(&root, &crate::work::open_write(&root)?, Utc::now())?;
        let seen = crate::reads::open_as(&root, viewer.as_ref())?;
        if let Some(mine) = crate::reads::own_sources(&seen, viewer.as_ref())? {
            out.items.retain(|s| mine.contains(&s.id));
        }
        Ok(out)
    })
    .await
}
