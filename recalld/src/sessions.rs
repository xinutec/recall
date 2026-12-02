//! Uploaded sessions: one discrete recording, such as a meeting, as opposed to
//! the continuous capture. The upload itself is `crate::upload`.
//!
//! Every mutating route is guarded to uploads (404 for no such source, 400 for
//! the continuous archive).

use crate::sources::SourceKind;
use crate::{reads, route, work};
use audiocore::instant::Stamp;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

crate::statements! {
    SESSION_FILES: Ingest = "SELECT filename FROM segments WHERE source = ?1 ORDER BY filename";
    SESSIONS: Meaning =
        "SELECT s.id, s.name, MIN(a.start_utc), MAX(a.end_utc), COUNT(t.id), \
                GROUP_CONCAT(DISTINCT CASE \
                    WHEN t.id IS NULL THEN NULL \
                    ELSE COALESCE(t.speaker_label, 'unknown') \
                END) \
         FROM sources s \
         JOIN audio_segments a ON a.source_id = s.id \
         LEFT JOIN rendered_lines t \
                ON t.audio_segment_id = a.id AND t.hidden_reason IS NULL \
         WHERE s.kind = ?1 \
         GROUP BY s.id \
         ORDER BY MIN(a.start_utc) DESC";
    SOURCE_KIND: Meaning =
        "SELECT kind FROM sources WHERE id = ?1";
    RENAME: Meaning =
        "UPDATE sources SET name = ?1 WHERE id = ?2";
    CLIP_COUNT: Ingest =
        "SELECT count(*) FROM segments WHERE source = ?1";
    REQUEUE_DIARIZE: Ingest =
        "UPDATE jobs SET state = 'queued', leased_until = NULL, done_utc = NULL
         WHERE kind = ?1 AND done_utc IS NOT NULL
           AND filename IN (SELECT filename FROM segments WHERE source = ?2)";
    SESSION_TURNS: Meaning =
        "SELECT t.start_utc, t.text, t.speaker_label, t.speaker_cluster \
         FROM rendered_lines t \
         WHERE t.source_id = ?1 AND t.hidden_reason IS NULL \
         ORDER BY t.start_utc, t.id";
    SESSION_AUDIO: Meaning =
        "SELECT id, path, start_utc FROM audio_segments WHERE source_id = ?1";
    DROP_SOURCE: Meaning =
        "DELETE FROM sources WHERE id = ?1";
    /// What people did to the session as a whole (its language, its voices'
    /// names); what they did to its clips goes with them.
    DROP_SESSION_EDITS: Meaning = "DELETE FROM edits WHERE source_id = ?1";
    DROP_SESSION_LINES: Meaning = "DELETE FROM rendered_lines WHERE source_id = ?1";
    TAGS_OF: Meaning =
        "SELECT tag FROM session_tags WHERE source_id = ?1 ORDER BY tag COLLATE NOCASE";
    DROP_TAGS: Meaning = "DELETE FROM session_tags WHERE source_id = ?1";
    ADD_TAG: Meaning = "INSERT INTO session_tags (source_id, tag) VALUES (?1, ?2)";
    KEEP_TAG: Meaning = "INSERT OR IGNORE INTO session_tags (source_id, tag) VALUES (?1, ?2)";
    TAGS_IN_USE: Meaning =
        "SELECT MIN(tag) FROM session_tags GROUP BY tag COLLATE NOCASE ORDER BY 1 COLLATE NOCASE";
}

#[derive(Debug, Serialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, rename = "Session")]
#[serde(rename_all = "camelCase")]
pub struct SessionOut {
    pub id: String,
    pub title: String,
    pub start: String,
    pub end: String,
    pub turn_count: i64,
    pub speakers: Vec<String>,
    /// The language every transcription of it uses; `None`: the model guesses.
    pub language: Option<String>,
    /// What its owner marked it with, in alphabetical order.
    pub tags: Vec<String>,
}

#[derive(Debug, Serialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, rename = "SessionList")]
pub struct SessionsOut {
    pub items: Vec<SessionOut>,
}

/// Every uploaded session, newest first. Only names a person gave are listed
/// as speakers; guesses have no trustworthy threshold.
pub fn sessions(conn: &Connection) -> rusqlite::Result<SessionsOut> {
    let mut stmt = SESSIONS.prepare(conn)?;
    let rows = stmt.query_map([SourceKind::Upload], |r| {
        let names: Option<String> = r.get(5)?;
        // GROUP_CONCAT's order is undefined.
        let mut speakers: Vec<String> = names
            .filter(|s| !s.is_empty())
            .map(|s| s.split(',').map(str::to_owned).collect())
            .unwrap_or_default();
        speakers.sort();
        Ok(SessionOut {
            id: r.get(0)?,
            title: r.get(1)?,
            start: r.get(2)?,
            end: r.get(3)?,
            turn_count: r.get(4)?,
            speakers,
            language: None,
            tags: Vec::new(),
        })
    })?;
    let mut items: Vec<SessionOut> = rows.collect::<rusqlite::Result<_>>()?;
    for session in &mut items {
        session.language = crate::labels_write::language_of(conn, &session.id)
            .map_err(|err| rusqlite::Error::ToSqlConversionFailure(err.into()))?
            .map(|l| l.code().to_owned());
        session.tags = tags_of(conn, &session.id)?;
    }
    Ok(SessionsOut { items })
}

#[derive(Debug)]
pub enum SessionError {
    Missing,
    /// The continuous archive, not an upload.
    NotAnUpload,
    NoAudio,
    Db(rusqlite::Error),
    Write(crate::labels_write::WriteError),
}

impl From<rusqlite::Error> for SessionError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Db(err)
    }
}

impl From<crate::labels_write::WriteError> for SessionError {
    fn from(err: crate::labels_write::WriteError) -> Self {
        Self::Write(err)
    }
}

impl SessionError {
    fn into_response(self, what: &str) -> Response {
        match self {
            Self::Missing => (StatusCode::NOT_FOUND, "no such session").into_response(),
            Self::NotAnUpload => {
                (StatusCode::BAD_REQUEST, "not an uploaded session").into_response()
            }
            Self::NoAudio => (StatusCode::BAD_REQUEST, "session has no audio").into_response(),
            Self::Db(err) => route::faulted(what, &err),
            Self::Write(err) => route::faulted(what, &err),
        }
    }
}

fn require_upload(conn: &Connection, source: &str) -> Result<(), SessionError> {
    let kind: Option<SourceKind> = SOURCE_KIND
        .query_row(conn, [source], |r| r.get(0))
        .optional()?;
    match kind {
        None => Err(SessionError::Missing),
        Some(SourceKind::Upload) => Ok(()),
        Some(_) => Err(SessionError::NotAnUpload),
    }
}

pub fn rename(conn: &Connection, source: &str, title: &str) -> Result<(), SessionError> {
    require_upload(conn, source)?;
    RENAME.execute(conn, (title, source))?;
    Ok(())
}

/// A word or short phrase a session is marked with, to find it again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag(String);

impl Tag {
    pub const MAX_CHARS: usize = 40;

    /// Trimmed, its inner spaces one each; empty or over [`Self::MAX_CHARS`]
    /// is refused.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let tag = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if tag.is_empty() {
            return Err("a tag cannot be empty".to_owned());
        }
        if tag.chars().count() > Self::MAX_CHARS {
            return Err(format!("a tag is at most {} characters", Self::MAX_CHARS));
        }
        Ok(Self(tag))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Each tag parsed, and one per spelling whatever its case, the first kept:
/// the table holds them so.
pub fn parse_tags(raw: &[String]) -> Result<Vec<Tag>, String> {
    let mut tags: Vec<Tag> = Vec::new();
    for tag in raw.iter().map(|t| Tag::parse(t)) {
        let tag = tag?;
        if !tags
            .iter()
            .any(|t| t.0.to_lowercase() == tag.0.to_lowercase())
        {
            tags.push(tag);
        }
    }
    Ok(tags)
}

/// Replace `source`'s tags with `tags`; none clears them.
pub fn set_tags(conn: &Connection, source: &str, tags: &[Tag]) -> Result<(), SessionError> {
    require_upload(conn, source)?;
    let tx = crate::sql::write_shared(conn)?;
    DROP_TAGS.execute(&tx, [source])?;
    for tag in tags {
        ADD_TAG.execute(&tx, (source, tag.as_str()))?;
    }
    tx.commit()?;
    Ok(())
}

/// `source`'s tags, alphabetical.
pub fn tags_of(conn: &Connection, source: &str) -> rusqlite::Result<Vec<String>> {
    TAGS_OF
        .prepare(conn)?
        .query_map([source], |r| r.get(0))?
        .collect()
}

/// Give `source` each of `tags` it lacks, keeping those it has: an upload sent
/// again must not undo a tag set since.
pub fn add_tags(conn: &Connection, source: &str, tags: &[Tag]) -> rusqlite::Result<()> {
    for tag in tags {
        KEEP_TAG.execute(conn, (source, tag.as_str()))?;
    }
    Ok(())
}

#[derive(Debug, Serialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, rename = "TagList")]
pub struct TagsOut {
    /// Every tag on the asker's sessions, once whatever its case, in order.
    pub items: Vec<String>,
}

pub fn tags_in_use(conn: &Connection) -> rusqlite::Result<TagsOut> {
    let items = TAGS_IN_USE
        .prepare(conn)?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(TagsOut { items })
}

/// Diarize a whole session again: its finished diarize jobs are re-queued, and
/// each clip keeps its result until the new one replaces it. Returns how many
/// were re-queued; zero if none had finished.
pub fn rediarize(
    meaning: &Connection,
    ingest: &Connection,
    source: &str,
) -> Result<usize, SessionError> {
    require_upload(meaning, source)?;
    let clips: i64 = CLIP_COUNT.query_row(ingest, [source], |r| r.get(0))?;
    if clips == 0 {
        return Err(SessionError::NoAudio);
    }
    let tx = crate::sql::write_shared(ingest)?;
    let requeued = REQUEUE_DIARIZE.execute(&tx, (audiocore::job::Kind::DiarizeSegment, source))?;
    tx.commit()?;
    Ok(requeued)
}

/// A language to pin: absent or empty, the model guesses. Only the
/// household's two ([`transcript::Language`]): the model guesses a third for
/// Dutch often enough that any other pin is likely a mistake.
pub fn parse_language(raw: Option<&str>) -> Result<Option<transcript::Language>, String> {
    match raw.map(str::trim) {
        None | Some("") => Ok(None),
        Some(code) => transcript::Language::from_code(code)
            .map(Some)
            .ok_or_else(|| format!("language must be \"nl\", \"en\" or empty, not {code:?}")),
    }
}

/// Pin (or unpin) `source`'s language and transcribe every clip again with it
/// ([`crate::retranscribe`]).
pub fn set_language(
    meaning: &Connection,
    ingest: &Connection,
    root: &std::path::Path,
    source: &str,
    language: Option<transcript::Language>,
) -> Result<crate::retranscribe::Requested, SessionError> {
    require_upload(meaning, source)?;
    let id = transcript::SourceId::parse(source).ok_or(SessionError::Missing)?;
    let files: Vec<String> = {
        let mut stmt = SESSION_FILES.prepare(ingest)?;
        let rows = stmt.query_map([source], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    if files.is_empty() {
        return Err(SessionError::NoAudio);
    }
    crate::labels_write::pin_language(meaning, ingest, root, &id, language)?;
    Ok(crate::retranscribe::request(ingest, &files)?)
}

/// Give a leased transcription job its session's pinned language, at lease
/// time so a change applies to the next one.
pub fn attach_language(
    root: &std::path::Path,
    job: &mut audiocore::work::Job,
) -> rusqlite::Result<()> {
    if job.kind != audiocore::job::Kind::TranscribeSegment {
        return Ok(());
    }
    job.language = crate::labels_write::language_of(&crate::reads::open(root)?, &job.source)
        .map_err(|err| rusqlite::Error::ToSqlConversionFailure(err.into()))?
        .map(|l| l.code().to_owned());
    Ok(())
}

// --- the transcript export --------------------------------------------------

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct BubbleOut {
    pub start: String,
    pub speaker: String,
    pub text: String,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct TranscriptExportOut {
    pub session: String,
    pub date: Option<String>,
    pub speakers: Vec<String>,
    pub turns: Vec<BubbleOut>,
}

/// One turn as the export reads it.
pub struct ExportTurn {
    pub start_utc: String,
    pub text: String,
    pub speaker_label: Option<String>,
    pub speaker_cluster: Option<String>,
}

/// A person's name, else the diarized voice, else "unknown".
fn who(turn: &ExportTurn) -> String {
    turn.speaker_label
        .clone()
        .or_else(|| turn.speaker_cluster.clone())
        .unwrap_or_else(|| "unknown".to_owned())
}

fn session_turns(conn: &Connection, source: &str) -> rusqlite::Result<Vec<ExportTurn>> {
    let mut stmt = SESSION_TURNS.prepare(conn)?;
    let rows = stmt.query_map([source], |r| {
        Ok(ExportTurn {
            start_utc: r.get(0)?,
            text: r.get(1)?,
            speaker_label: r.get(2)?,
            speaker_cluster: r.get(3)?,
        })
    })?;
    rows.collect()
}

/// The finished transcript, consecutive same-speaker turns merged, and
/// deterministic. Times are in the machine's local zone (the pod's is UTC).
pub fn clean_transcript(source: &str, turns: &[ExportTurn]) -> TranscriptExportOut {
    let mut bubbles: Vec<BubbleOut> = Vec::new();
    let mut speakers: Vec<String> = Vec::new();
    for turn in turns {
        let speaker = who(turn);
        match bubbles.last_mut() {
            Some(last) if last.speaker == speaker => {
                format!("{} {}", last.text, turn.text)
                    .trim()
                    .clone_into(&mut last.text);
            }
            _ => bubbles.push(BubbleOut {
                start: local_iso(&turn.start_utc),
                speaker,
                text: turn.text.clone(),
            }),
        }
        if let Some(label) = &turn.speaker_label
            && !speakers.contains(label)
        {
            speakers.push(label.clone());
        }
    }
    TranscriptExportOut {
        session: source.to_owned(),
        date: bubbles.first().map(|b| b.start.clone()),
        speakers,
        turns: bubbles,
    }
}

/// A stored instant in the local zone, or unchanged if it will not parse.
fn local_iso(stored: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(stored).map_or_else(
        |_| stored.to_owned(),
        |t| {
            t.with_timezone(&chrono::Local)
                .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, false)
        },
    )
}

// --- HTTP -------------------------------------------------------------------

#[derive(Deserialize, ts_rs::TS)]
#[ts(export, rename = "SessionRenameRequest")]
pub struct RenameIn {
    title: String,
}

#[derive(Deserialize, ts_rs::TS)]
#[ts(export, rename = "VoiceNameRequest")]
pub struct VoiceNameIn {
    cluster: String,
    #[ts(optional = nullable)]
    name: Option<String>,
}

pub async fn sessions_route(
    State(st): State<Arc<reads::State>>,
    asked: crate::webauth::Asked,
) -> Response {
    let viewer = crate::webauth::viewer(asked);
    let root = st.root.clone();
    route::json("sessions", move || {
        sessions(&reads::open_as(&root, viewer.as_ref())?)
    })
    .await
}

/// `GET /api/tags`: the names a phone's picker offers.
pub async fn tags_in_use_route(
    State(st): State<Arc<reads::State>>,
    asked: crate::webauth::Asked,
) -> Response {
    let viewer = crate::webauth::viewer(asked);
    let root = st.root.clone();
    route::json("tags", move || {
        tags_in_use(&reads::open_as(&root, viewer.as_ref())?)
    })
    .await
}

pub async fn rename_route(
    State(st): State<Arc<reads::State>>,
    asked: crate::webauth::Asked,
    Path(source): Path<String>,
    axum::Json(body): axum::Json<RenameIn>,
) -> Response {
    let viewer = crate::webauth::viewer(asked);
    if let Err(refused) = crate::reads::check(
        &st.root,
        viewer.as_ref(),
        vec![crate::reads::Target::Source(source.clone())],
    )
    .await
    {
        return refused;
    }
    let title = body.title.trim().to_owned();
    if title.is_empty() {
        return (StatusCode::BAD_REQUEST, "title required").into_response();
    }
    let root = st.root.clone();
    match tokio::task::spawn_blocking(move || rename(&work::open_write(&root)?, &source, &title))
        .await
    {
        Ok(Ok(())) => route::ack(),
        Ok(Err(err)) => err.into_response("session rename"),
        Err(err) => route::faulted("session rename task", &err),
    }
}

pub async fn rediarize_route(
    State(st): State<Arc<reads::State>>,
    asked: crate::webauth::Asked,
    Path(source): Path<String>,
) -> Response {
    let viewer = crate::webauth::viewer(asked);
    if let Err(refused) = crate::reads::check(
        &st.root,
        viewer.as_ref(),
        vec![crate::reads::Target::Source(source.clone())],
    )
    .await
    {
        return refused;
    }
    let root = st.root.clone();
    match tokio::task::spawn_blocking(move || {
        let meaning = work::open_write(&root)?;
        let ingest = crate::store::open(&root)?;
        rediarize(&meaning, &ingest, &source)
    })
    .await
    {
        Ok(Ok(_)) => route::ack(),
        Ok(Err(err)) => err.into_response("session rediarize"),
        Err(err) => route::faulted("session rediarize task", &err),
    }
}

#[derive(Deserialize, ts_rs::TS)]
#[ts(export, rename = "SessionTagsRequest")]
pub struct TagsIn {
    /// Every tag the session should have; empty clears them.
    tags: Vec<String>,
}

/// `PUT /api/sessions/{source}/tags`: replace the session's tags.
pub async fn tags_route(
    State(st): State<Arc<reads::State>>,
    asked: crate::webauth::Asked,
    Path(source): Path<String>,
    axum::Json(body): axum::Json<TagsIn>,
) -> Response {
    let viewer = crate::webauth::viewer(asked);
    if let Err(refused) = crate::reads::check(
        &st.root,
        viewer.as_ref(),
        vec![crate::reads::Target::Source(source.clone())],
    )
    .await
    {
        return refused;
    }
    let tags = match parse_tags(&body.tags) {
        Ok(tags) => tags,
        Err(why) => return (StatusCode::BAD_REQUEST, why).into_response(),
    };
    let root = st.root.clone();
    match tokio::task::spawn_blocking(move || set_tags(&work::open_write(&root)?, &source, &tags))
        .await
    {
        Ok(Ok(())) => route::ack(),
        Ok(Err(err)) => err.into_response("session tags"),
        Err(err) => route::faulted("session tags task", &err),
    }
}

#[derive(Deserialize, ts_rs::TS)]
#[ts(export, rename = "SessionLanguageRequest")]
pub struct LanguageIn {
    /// `"nl"`, `"en"`, or null for the model's guess.
    #[ts(optional = nullable)]
    language: Option<String>,
}

/// `POST /api/sessions/{source}/language`: pin the language and transcribe again.
pub async fn language_route(
    State(st): State<Arc<reads::State>>,
    asked: crate::webauth::Asked,
    Path(source): Path<String>,
    axum::Json(body): axum::Json<LanguageIn>,
) -> Response {
    let viewer = crate::webauth::viewer(asked);
    if let Err(refused) = crate::reads::check(
        &st.root,
        viewer.as_ref(),
        vec![crate::reads::Target::Source(source.clone())],
    )
    .await
    {
        return refused;
    }
    let language = match parse_language(body.language.as_deref()) {
        Ok(language) => language,
        Err(why) => return (StatusCode::BAD_REQUEST, why).into_response(),
    };
    let root = st.root.clone();
    match tokio::task::spawn_blocking(move || {
        let meaning = work::open_write(&root)?;
        let ingest = crate::store::open(&root)?;
        set_language(&meaning, &ingest, &root, &source, language)
    })
    .await
    {
        Ok(Ok(_)) => route::ack(),
        Ok(Err(err)) => err.into_response("session language"),
        Err(err) => route::faulted("session language task", &err),
    }
}

pub async fn name_voice_route(
    State(st): State<Arc<reads::State>>,
    asked: crate::webauth::Asked,
    Path(source): Path<String>,
    axum::Json(body): axum::Json<VoiceNameIn>,
) -> Response {
    let viewer = crate::webauth::viewer(asked);
    if let Err(refused) = crate::reads::check(
        &st.root,
        viewer.as_ref(),
        vec![crate::reads::Target::Source(source.clone())],
    )
    .await
    {
        return refused;
    }
    let root = st.root.clone();
    // An empty name clears the label.
    let name = body
        .name
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty());
    let Some(source) = transcript::SourceId::parse(&source) else {
        return (StatusCode::NOT_FOUND, "no such session").into_response();
    };
    match tokio::task::spawn_blocking(move || -> Result<bool, SessionError> {
        let meaning = work::open_write(&root)?;
        let ingest = crate::store::open(&root)?;
        Ok(crate::labels_write::name_voice(
            &meaning,
            &ingest,
            &root,
            &source,
            &body.cluster,
            name.as_deref(),
        )?)
    })
    .await
    {
        Ok(Ok(_)) => route::ack(),
        Ok(Err(err)) => err.into_response("name voice"),
        Err(err) => route::faulted("name voice task", &err),
    }
}

pub async fn transcript_route(
    State(st): State<Arc<reads::State>>,
    asked: crate::webauth::Asked,
    Path(source): Path<String>,
) -> Response {
    let viewer = crate::webauth::viewer(asked);
    if let Err(refused) = crate::reads::check(
        &st.root,
        viewer.as_ref(),
        vec![crate::reads::Target::Source(source.clone())],
    )
    .await
    {
        return refused;
    }
    let root = st.root.clone();
    route::json("session transcript", move || {
        let conn = reads::open_as(&root, viewer.as_ref())?;
        let turns = session_turns(&conn, &source)?;
        Ok(clean_transcript(&source, &turns))
    })
    .await
}

// --- deleting a session ------------------------------------------------------

/// Proof that an upload's meaning-plane rows were deleted: the only thing
/// [`crate::store::forget_upload`] accepts, and only [`delete_session`] makes
/// one, so ingest rows can be removed only for a deleted upload, never for
/// household capture.
#[derive(Debug)]
pub struct DeletedUpload {
    source: String,
    paths: Vec<String>,
}

impl DeletedUpload {
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The audio files the deleted rows named, for the caller to unlink.
    pub fn paths(&self) -> &[String] {
        &self.paths
    }
}

/// Delete an uploaded session and everything derived from it: the one
/// irreversible operation (everything else hides, supersedes or re-derives),
/// so it is guarded to uploads by `require_upload`.
///
/// Each deleted segment is remembered in `deleted_segments`, in the same
/// transaction, so uploading it again is refused (`upload::was_deleted`).
/// `clips`: the session's clip ids, from the ingest plane.
pub fn delete_session(
    conn: &mut Connection,
    source: &str,
    clips: &[transcript::ClipId],
    now: &Stamp,
) -> Result<DeletedUpload, SessionError> {
    require_upload(conn, source)?;
    let id = transcript::SourceId::parse(source).ok_or(SessionError::Missing)?;
    let tx = crate::sql::write(conn)?;
    let recordings: Vec<crate::forget::Recording> = {
        let mut stmt = SESSION_AUDIO.prepare(&tx)?;
        let rows = stmt.query_map([source], |r| {
            Ok(crate::forget::Recording {
                id: r.get(0)?,
                source: id.clone(),
                path: r.get(1)?,
                start: r.get(2)?,
            })
        })?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    crate::forget::drop_recordings(&tx, &recordings, clips, &[], now)?;
    DROP_SESSION_EDITS.execute(&tx, [source])?;
    DROP_SESSION_LINES.execute(&tx, [source])?;
    DROP_TAGS.execute(&tx, [source])?;
    DROP_SOURCE.execute(&tx, [source])?;
    tx.commit()?;
    Ok(DeletedUpload {
        source: source.to_owned(),
        paths: recordings.into_iter().map(|r| r.path).collect(),
    })
}

/// Unlink a deleted session's audio and its own directory, and its ingest
/// directory only if empty: anything still there is not this delete's. The
/// rows are already gone, so a file that stays is returned with why, for the
/// fault log; one already gone is not.
#[must_use]
pub fn remove_files(
    root: &std::path::Path,
    source: &str,
    paths: &[String],
) -> Vec<(String, std::io::Error)> {
    let mut left = Vec::new();
    for path in paths {
        match std::fs::remove_file(path) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                left.push((path.clone(), err));
            }
            _ => {}
        }
    }
    let own = root.join(source);
    if own.is_dir() {
        let _ = std::fs::remove_dir_all(&own);
    }
    let _ = std::fs::remove_dir(crate::store::source_dir(root, source));
    left
}

pub async fn delete_route(
    State(st): State<Arc<reads::State>>,
    asked: crate::webauth::Asked,
    Path(source): Path<String>,
) -> Response {
    let viewer = crate::webauth::viewer(asked);
    if let Err(refused) = crate::reads::check(
        &st.root,
        viewer.as_ref(),
        vec![crate::reads::Target::Source(source.clone())],
    )
    .await
    {
        return refused;
    }
    // Checked where its paths are built, not only by the lookup inside
    // `delete_session`: a `..` must never reach `remove_dir_all`.
    if !audiocore::names::valid_source(&source) {
        return SessionError::Missing.into_response("session delete");
    }
    let root = st.root.clone();
    let now = audiocore::instant::Stamp::now();
    let done = tokio::task::spawn_blocking(move || -> Result<(), SessionError> {
        let mut ingest = crate::store::open(&root)?;
        let clips: Vec<transcript::ClipId> = crate::clips::of_source(&ingest, &source)
            .map_err(crate::labels_write::WriteError::from)?
            .iter()
            .map(|c| c.id)
            .collect();
        let deleted = {
            let mut conn = work::open_write(&root)?;
            delete_session(&mut conn, &source, &clips, &now)?
        };
        // The ingest plane holds the session's words in its jobs.
        crate::store::forget_upload(&mut ingest, &deleted)?;
        // Files only after the commits, in case a delete rolls back.
        for (path, err) in remove_files(&root, &source, deleted.paths()) {
            route::record("session delete left audio", &format!("{path}: {err}"));
        }
        Ok(())
    });
    match done.await {
        Ok(Ok(())) => route::ack(),
        Ok(Err(err)) => err.into_response("session delete"),
        Err(err) => route::faulted("session delete task", &err),
    }
}
