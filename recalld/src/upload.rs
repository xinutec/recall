//! Uploading a recording (an appointment, a meeting) as a new session. It is
//! listed at once with zero turns while the runner transcribes it.
//!
//! [`register`] makes the session visible in the meaning plane; [`deliver`]
//! puts the blob where the work queue looks. The container is kept as
//! uploaded; ffprobe validates it.

use audiocore::instant;
use audiocore::instant::IngestStamp;
use chrono::{DateTime, Datelike, SubsecRound, TimeZone, Timelike, Utc};
use chrono_tz::Europe::London;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::process::Command;

crate::statements! {
    ADD_SOURCE: Meaning =
        "INSERT INTO sources (id, name, kind, owner) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(id) DO NOTHING";
    ADD_AUDIO_SEGMENT: Meaning =
        "INSERT OR IGNORE INTO audio_segments \
             (source_id, path, start_utc, end_utc, sample_rate, channels) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)";
    WAS_DELETED: Meaning =
        "SELECT EXISTS (SELECT 1 FROM deleted_segments WHERE source_id = ?1 AND start_utc = ?2)";
}

/// Accepted containers. Each must also parse as `audiocore::names::Extension`,
/// or the fetch that would transcribe it 400s; a test holds the two together.
pub const AUDIO_SUFFIXES: &[&str] = &[
    ".mp3", ".m4a", ".mp4", ".wav", ".flac", ".aac", ".ogg", ".opus", ".webm",
];

const S16_BYTES_PER_SAMPLE: usize = 2;

#[derive(Debug)]
pub enum UploadError {
    /// ffprobe or ffmpeg could not read it.
    Unreadable,
    /// The client's `start` is not an ISO-8601 instant.
    BadStart,
    /// This recording was uploaded and then deleted: a deletion is final.
    Deleted,
    Io(std::io::Error),
    Db(rusqlite::Error),
    /// Pinning the language the uploader chose failed.
    Pin(crate::labels_write::WriteError),
}

impl From<std::io::Error> for UploadError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<rusqlite::Error> for UploadError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Db(err)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Media {
    pub duration_s: f64,
    pub sample_rate: i64,
    pub channels: i64,
}

/// What `ffprobe -of json -show_entries stream=sample_rate,channels` prints.
#[derive(serde::Deserialize)]
struct Probed {
    streams: Vec<ProbedStream>,
}

/// ffprobe reports `sample_rate` as a string and `channels` as a number.
#[derive(serde::Deserialize)]
struct ProbedStream {
    sample_rate: String,
    channels: i64,
}

/// Sample rate and channels from the header; the duration by decoding, since
/// segment-muxer output has none in its header.
pub fn probe(path: &Path) -> Result<Media, UploadError> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-of",
            "json",
            "-show_entries",
            "stream=sample_rate,channels",
        ])
        .arg(path)
        .output()?;
    if !out.status.success() {
        return Err(UploadError::Unreadable);
    }
    let probed: Probed =
        serde_json::from_slice(&out.stdout).map_err(|_| UploadError::Unreadable)?;
    let stream = probed.streams.first().ok_or(UploadError::Unreadable)?;
    let sample_rate: i64 = stream
        .sample_rate
        .parse()
        .map_err(|_| UploadError::Unreadable)?;
    let channels = stream.channels;
    if sample_rate <= 0 || channels <= 0 {
        return Err(UploadError::Unreadable);
    }
    Ok(Media {
        duration_s: decode_duration(path, sample_rate, channels)?,
        sample_rate,
        channels,
    })
}

/// Exact duration by decoding to raw PCM and counting bytes; works where
/// ffmpeg reports `time=N/A`.
fn decode_duration(path: &Path, sample_rate: i64, channels: i64) -> Result<f64, UploadError> {
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-i"])
        .arg(path)
        .args([
            "-f",
            "s16le",
            "-ac",
            &channels.to_string(),
            "-ar",
            &sample_rate.to_string(),
            "-",
        ])
        .output()?;
    if !out.status.success() {
        return Err(UploadError::Unreadable);
    }
    let frames = out.stdout.len() / (S16_BYTES_PER_SAMPLE * channels as usize);
    Ok(frames as f64 / sample_rate as f64)
}

/// The suffix, lowercased, including the dot; empty when there is none.
pub fn suffix_of(filename: &str) -> String {
    Path::new(filename)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .unwrap_or_default()
}

/// A meeting's id and default title, from its start in Europe/London (the
/// pod's zone is UTC).
pub fn meeting_id(started: DateTime<Utc>) -> (String, String) {
    let local = started.with_timezone(&London);
    // When the clocks go back, 01:00-02:00 happens twice: the second pass is
    // marked, or two meetings would share an id. Derived from the instant, so a
    // re-upload gets the same id.
    let marker = repeated_hour_marker(started, &local);
    (
        format!(
            "meeting-{:04}{:02}{:02}-{:02}{:02}{}",
            local.year(),
            local.month(),
            local.day(),
            local.hour(),
            local.minute(),
            marker
                .as_ref()
                .map_or(String::new(), |z| format!("-{}", z.to_lowercase()))
        ),
        format!(
            "Meeting {:04}-{:02}-{:02} {:02}:{:02}{}",
            local.year(),
            local.month(),
            local.day(),
            local.hour(),
            local.minute(),
            marker.as_ref().map_or(String::new(), |z| format!(" {z}"))
        ),
    )
}

/// The zone abbreviation for the second pass through a repeated local hour;
/// otherwise `None`.
fn repeated_hour_marker(started: DateTime<Utc>, local: &DateTime<chrono_tz::Tz>) -> Option<String> {
    use chrono::offset::LocalResult;
    match London.from_local_datetime(&local.naive_local()) {
        LocalResult::Ambiguous(_, latest) if latest.with_timezone(&Utc) == started => {
            Some(local.format("%Z").to_string())
        }
        _ => None,
    }
}

/// Where the uploaded file lands: the ingest plane, so it is transcribed like a
/// microphone clip.
pub fn stored_path(root: &Path, source: &str, started: DateTime<Utc>, suffix: &str) -> PathBuf {
    let stamp = format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}",
        started.year(),
        started.month(),
        started.day(),
        started.hour(),
        started.minute(),
        started.second()
    );
    crate::store::source_dir(root, source).join(format!("{source}-{stamp}{suffix}"))
}

/// Record the blob in the ingest plane, so the queue sees it. Idempotent: the
/// same name is the same recording.
pub fn deliver(
    ingest: &Connection,
    source: &transcript::SourceId,
    path: &Path,
    started: DateTime<Utc>,
    bytes: usize,
    sha256: &str,
    now: DateTime<Utc>,
) -> rusqlite::Result<()> {
    let filename = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    if crate::store::lookup(ingest, &filename)?.is_some() {
        return Ok(());
    }
    crate::store::insert(
        ingest,
        &crate::store::Row {
            source: source.clone(),
            filename,
            start_utc: IngestStamp::of(started),
            bytes: bytes as u64,
            sha256: sha256.to_owned(),
            received_utc: IngestStamp::of(now),
            sent_utc: None,
        },
    )
}

/// Whether a person deleted the recording `source` started at `started`.
pub fn was_deleted(
    conn: &Connection,
    source: &str,
    started: DateTime<Utc>,
) -> rusqlite::Result<bool> {
    WAS_DELETED.query_row(
        conn,
        (source, instant::python_isoformat_utc(started)),
        |r| r.get(0),
    )
}

/// Register the source and its one audio segment. A re-upload keeps the title
/// and owner the session already has.
pub fn register(
    conn: &Connection,
    source: &str,
    name: &str,
    owner: Option<&str>,
    path: &Path,
    started: DateTime<Utc>,
    media: Media,
) -> Result<(), UploadError> {
    ADD_SOURCE.execute(
        conn,
        (source, name, crate::sources::SourceKind::Upload, owner),
    )?;
    let end = started + chrono::Duration::microseconds((media.duration_s * 1e6).round() as i64);
    ADD_AUDIO_SEGMENT.execute(
        conn,
        rusqlite::params![
            source,
            path.to_string_lossy(),
            instant::python_isoformat_utc(started),
            instant::python_isoformat_utc(end),
            media.sample_rate,
            media.channels,
        ],
    )?;
    Ok(())
}

// dev-lint: sanitises path argv — one of the fixed audio suffixes
pub fn is_supported(suffix: &str) -> bool {
    AUDIO_SUFFIXES.contains(&suffix)
}

/// The client's `start`, or now, to the whole second: the filename carries
/// whole seconds, and the clip's audio row is found by the start parsed from it.
pub fn started_at(raw: &str) -> Result<DateTime<Utc>, UploadError> {
    let started = if raw.is_empty() {
        Utc::now()
    } else {
        instant::parse_utc(raw).ok_or(UploadError::BadStart)?
    };
    Ok(started.trunc_subsecs(0))
}

/// The new session as the list shows it.
pub fn created(
    source: &str,
    title: &str,
    started: DateTime<Utc>,
    duration_s: f64,
    language: Option<transcript::Language>,
    tags: Vec<crate::tags::SessionTag>,
) -> crate::sessions::SessionOut {
    let end = started + chrono::Duration::microseconds((duration_s * 1e6).round() as i64);
    crate::sessions::SessionOut {
        id: source.to_owned(),
        title: title.to_owned(),
        start: instant::python_isoformat_utc(started),
        end: instant::python_isoformat_utc(end),
        turn_count: 0,
        speakers: Vec::new(),
        language: language.map(|l| l.code().to_owned()),
        tags,
    }
}

/// For tests to state the zone they assert about.
pub fn london_offset_hours(at: DateTime<Utc>) -> i32 {
    use chrono::Offset;
    London
        .from_utc_datetime(&at.naive_utc())
        .offset()
        .fix()
        .local_minus_utc()
        / 3600
}

// --- HTTP -------------------------------------------------------------------

use crate::{reads, route, work};
use axum::extract::{Multipart, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use std::sync::Arc;

/// The three parts the form carries. `title` and `start` are optional.
struct Form {
    filename: String,
    bytes: Vec<u8>,
    title: String,
    start: String,
    /// `nl`, `en`, or empty for the model's guess (`sessions::parse_language`).
    language: String,
    /// Each `tag` field: a tag's id (`tags::parse_ids`).
    tags: Vec<String>,
}

#[expect(clippy::result_large_err, reason = "the Err is the HTTP response")]
async fn read_form(mut parts: Multipart) -> Result<Form, Response> {
    let (mut filename, mut bytes, mut title, mut start, mut language) =
        (None, None, String::new(), String::new(), String::new());
    let mut tags = Vec::new();
    loop {
        let field = match parts.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => break,
            Err(err) => {
                return Err(
                    (StatusCode::BAD_REQUEST, format!("malformed upload: {err}")).into_response(),
                );
            }
        };
        match field.name().unwrap_or_default().to_owned().as_str() {
            "audio" => {
                filename = Some(field.file_name().unwrap_or_default().to_owned());
                bytes = Some(
                    field
                        .bytes()
                        .await
                        .map_err(|err| {
                            (
                                StatusCode::BAD_REQUEST,
                                format!("could not read audio: {err}"),
                            )
                                .into_response()
                        })?
                        .to_vec(),
                );
            }
            "title" => title = field.text().await.unwrap_or_default(),
            "start" => start = field.text().await.unwrap_or_default(),
            "language" => language = field.text().await.unwrap_or_default(),
            // One field per tag, so a tag may hold any character.
            "tag" => tags.push(field.text().await.unwrap_or_default()),
            _ => {}
        }
    }
    let (Some(filename), Some(bytes)) = (filename, bytes) else {
        return Err((StatusCode::BAD_REQUEST, "an audio file is required").into_response());
    };
    Ok(Form {
        filename,
        bytes,
        title,
        start,
        language,
        tags,
    })
}

/// What a form says, once every field is one recall accepts.
struct Checked {
    started: DateTime<Utc>,
    suffix: String,
    language: Option<transcript::Language>,
    tags: Vec<i64>,
}

/// The form's fields as recall keeps them, or why one is refused.
fn check(form: &Form) -> Result<Checked, String> {
    let started = started_at(form.start.trim())
        .map_err(|_| "a valid ISO 8601 time is required".to_owned())?;
    let suffix = suffix_of(&form.filename);
    if !is_supported(&suffix) {
        return Err(format!("unsupported audio type {suffix:?}"));
    }
    Ok(Checked {
        started,
        suffix,
        language: crate::sessions::parse_language(Some(&form.language))?,
        tags: crate::tags::parse_ids(&form.tags)?,
    })
}

pub async fn create_session_route(
    State(st): State<Arc<reads::State>>,
    viewer: Option<axum::Extension<crate::webauth::Viewer>>,
    parts: Multipart,
) -> Response {
    // The uploader's: the gate admits no upload without someone to own it.
    let owner = viewer.map(|axum::Extension(v)| v.user_id);
    let form = match read_form(parts).await {
        Ok(form) => form,
        Err(response) => return response,
    };
    let Checked {
        started,
        suffix,
        language,
        tags,
    } = match check(&form) {
        Ok(checked) => checked,
        Err(why) => return (StatusCode::BAD_REQUEST, why).into_response(),
    };
    let root = st.root.clone();
    let title = form.title.trim().to_owned();

    let done = tokio::task::spawn_blocking(
        move || -> Result<crate::sessions::SessionOut, UploadError> {
            let (source, default_title) = meeting_id(started);
            let name = if title.is_empty() {
                default_title
            } else {
                title
            };
            let meaning = work::open_write(&root)?;
            if was_deleted(&meaning, &source, started)? {
                return Err(UploadError::Deleted);
            }
            let path = stored_path(&root, &source, started, &suffix);
            std::fs::create_dir_all(path.parent().expect("a file has a parent"))?;
            std::fs::write(&path, &form.bytes)?;
            // An unreadable file is not left behind.
            let media = match probe(&path) {
                Ok(media) => media,
                Err(err) => {
                    let _ = std::fs::remove_file(&path);
                    return Err(err);
                }
            };
            let ingest = crate::store::open(&root)?;
            register(
                &meaning,
                &source,
                &name,
                owner.as_deref(),
                &path,
                started,
                media,
            )?;
            // Before the ingest row, so the first transcription leases with it.
            let id = transcript::SourceId::parse(&source).expect("meeting_id spells a source id");
            if let Some(language) = language {
                crate::labels_write::pin_language(&meaning, &ingest, &root, &id, Some(language))
                    .map_err(UploadError::Pin)?;
            }
            deliver(
                &ingest,
                &id,
                &path,
                started,
                form.bytes.len(),
                &crate::ingest::sha256_hex(&form.bytes),
                Utc::now(),
            )?;
            crate::tags::add_for_upload(&meaning, &source, &tags)?;
            let tags = crate::tags::of_session(&meaning, &source)?;
            Ok(created(
                &source,
                &name,
                started,
                media.duration_s,
                language,
                tags,
            ))
        },
    );

    match done.await {
        Ok(Ok(session)) => axum::Json(session).into_response(),
        Ok(Err(UploadError::Unreadable)) => {
            (StatusCode::BAD_REQUEST, "could not read audio").into_response()
        }
        Ok(Err(UploadError::BadStart)) => {
            (StatusCode::BAD_REQUEST, "a valid ISO 8601 time is required").into_response()
        }
        Ok(Err(UploadError::Deleted)) => {
            (StatusCode::GONE, "this recording was deleted").into_response()
        }
        Ok(Err(UploadError::Io(err))) => route::faulted("upload write", &err),
        Ok(Err(UploadError::Db(err))) => route::faulted("upload register", &err),
        Ok(Err(UploadError::Pin(err))) => route::faulted("upload language", &err),
        Err(err) => route::faulted("upload task", &err),
    }
}
