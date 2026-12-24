//! The browsing API's client.
//!
//! The types mirror `recalld::reads` field for field, declared separately: a
//! client compiled against the server's own structs could not notice the HTTP
//! contract changing.

use serde::{Deserialize, Serialize};

/// A shown line's id, as `recalld::line::LineId` sends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct LineId(pub i64);

/// A tag's id, as `recalld::tags::TagId` sends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TagId(pub i64);

impl std::fmt::Display for LineId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::str::FromStr for LineId {
    type Err = std::num::ParseIntError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        s.parse().map(Self)
    }
}

/// One turn, as `recalld::reads::TranscriptOut` serialises it.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Turn {
    pub id: LineId,
    pub start: String,
    pub end: String,
    pub text: String,
    pub language: Option<String>,
    pub speaker: Option<Speaker>,
    pub confidence: Option<f64>,
    pub model: Option<String>,
    pub tier: String,
    pub hidden: Option<String>,
    pub source: Option<String>,
    pub cluster: Option<String>,
}

/// Who a turn is put down to, as `recalld::reads::SpeakerOut` serialises it.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Speaker {
    Named { name: String },
    Guessed { name: String, score: f64 },
}

#[derive(Debug, Deserialize)]
pub struct Items {
    pub items: Vec<Turn>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub items: Vec<Turn>,
    pub has_more: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub active: bool,
    pub last_active: Option<String>,
    pub recording: bool,
}

#[derive(Debug, Deserialize)]
pub struct Sources {
    pub items: Vec<Source>,
}

/// What `/api/capture` says about the recorders. Read-only: this crate never
/// opens or closes a recording window.
#[expect(clippy::struct_excessive_bools, reason = "the route sends these five")]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capture {
    pub running: bool,
    /// The open window's end; none while off.
    pub until: Option<String>,
    /// Whether that window is paused.
    pub held: bool,
    /// What the recorders were asked to do.
    pub desired_running: bool,
    /// Whether `running` agrees with `desired_running`.
    pub settled: bool,
    pub mic_reachable: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    pub title: String,
    pub start: String,
    pub end: String,
    pub turn_count: i64,
    /// Confirmed names only: on unfamiliar audio a stranger can score 0.95
    /// against an enrolled voice.
    pub speakers: Vec<String>,
    pub tags: Vec<SessionTag>,
}

/// A tag as a session carries it.
#[derive(Debug, Deserialize, PartialEq, Eq)]
pub struct SessionTag {
    pub id: TagId,
    pub name: String,
    pub color: String,
}

/// One of the asker's tags.
#[derive(Debug, Deserialize)]
pub struct Tag {
    pub id: TagId,
    pub name: String,
    pub color: String,
    pub description: String,
    pub sessions: i64,
}

#[derive(Debug, Deserialize)]
struct Tags {
    items: Vec<Tag>,
}

#[derive(Debug, Deserialize)]
pub struct Sessions {
    pub items: Vec<Session>,
}

/// One speaker's consecutive turns, merged.
#[derive(Debug, Deserialize)]
pub struct Bubble {
    pub start: String,
    pub speaker: String,
    pub text: String,
}

#[derive(Debug, Deserialize)]
pub struct Export {
    pub session: String,
    pub date: Option<String>,
    pub speakers: Vec<String>,
    pub turns: Vec<Bubble>,
}

/// One shown line, with the other microphones' versions of it.
#[derive(Debug, Deserialize)]
pub struct Moment {
    pub start: String,
    pub end: String,
    /// The best mic's version.
    pub primary: Turn,
    pub alternates: Vec<Turn>,
    pub sources: Vec<String>,
}

/// A run of turns with no long silence in it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    pub start: String,
    pub end: String,
    pub turn_count: usize,
    pub speakers: Vec<String>,
    pub preview: String,
    pub moments: Vec<Moment>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversations {
    pub items: Vec<Conversation>,
    pub has_more: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewId {
    // dev-lint: allow-bare-integer-id one answer for two kinds, a corrected line and a glossary term
    pub new_id: i64,
}

#[derive(Debug)]
pub enum Error {
    /// Unreachable, or an error status.
    Http(String),
    /// A body this cannot read.
    Body(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Http(e) => write!(f, "recall api: {e}"),
            Self::Body(e) => write!(f, "unreadable response: {e}"),
        }
    }
}

impl std::error::Error for Error {}

/// Clips per re-transcription request: `recalld::retranscribe::MAX_PER_REQUEST`,
/// held equal by a test.
pub const RETRANSCRIBE_BATCH: usize = 1000;

#[derive(Debug, Deserialize)]
pub struct Requested {
    pub queued: Vec<String>,
    /// No finished transcription to redo.
    pub skipped: Vec<String>,
}

/// A clip that lost speech to a repetition loop.
#[derive(Debug, Deserialize)]
pub struct Candidate {
    pub filename: String,
    pub looped_speech_s: f64,
}

/// The saved browsing session, under `$HOME`. The transcript routes need one;
/// exempting them for device tokens would open the archive to every device.
pub const SESSION_FILE: &str = ".config/recall/session";

pub const HOW_TO_SIGN_IN: &str = concat!(
    "no session — sign in at https://recall.xinutec.org/ in a browser, then save the
",
    "value of the `recall_session` cookie:
",
    "
",
    "    umask 077; printf %s '<cookie value>' > ~/.config/recall/session
",
    "
",
    "or pass it as RECALL_SESSION in the environment. It is valid for seven days."
);

pub struct Api {
    base: String,
    /// The `recall_session` cookie. `None` still works for `sources` and
    /// `capture`, so its absence is an error only when a request is refused.
    session: Option<String>,
    agent: ureq::Agent,
}

impl Api {
    #[must_use]
    pub fn new(base: &str, session: Option<String>) -> Self {
        Self {
            base: base.trim_end_matches('/').to_owned(),
            session,
            // A recalld that stops answering fails the command instead of holding it.
            agent: ureq::AgentBuilder::new()
                .timeout_connect(std::time::Duration::from_secs(15))
                .timeout_read(std::time::Duration::from_secs(120))
                .timeout_write(std::time::Duration::from_secs(120))
                .build(),
        }
    }

    /// `RECALL_SESSION`, else [`SESSION_FILE`]. Trimmed: a trailing newline
    /// fails the signature.
    #[must_use]
    pub fn saved_session() -> Option<String> {
        if let Ok(from_env) = std::env::var("RECALL_SESSION")
            && !from_env.trim().is_empty()
        {
            return Some(from_env.trim().to_owned());
        }
        let home = std::env::var_os("HOME")?;
        let raw = std::fs::read_to_string(std::path::Path::new(&home).join(SESSION_FILE)).ok()?;
        let trimmed = raw.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    }

    fn signed(&self, req: ureq::Request) -> ureq::Request {
        match &self.session {
            Some(cookie) => req.set("cookie", &format!("recall_session={cookie}")),
            None => req,
        }
    }

    /// A transport error; a 401 carries sign-in instructions.
    fn refused(&self, err: &ureq::Error) -> Error {
        if matches!(err, ureq::Error::Status(401, _)) {
            let why = if self.session.is_some() {
                "session rejected (expired, or minted with a different secret)"
            } else {
                "not signed in"
            };
            return Error::Http(format!("{why}\n\n{HOW_TO_SIGN_IN}"));
        }
        Error::Http(err.to_string())
    }

    fn get<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T, Error> {
        let response = self
            .signed(self.agent.get(&format!("{}{path}", self.base)))
            .call()
            .map_err(|e| self.refused(&e))?;
        serde_json::from_reader(response.into_reader()).map_err(|e| Error::Body(e.to_string()))
    }

    /// Full-text search.
    ///
    /// # Errors
    /// If recalld is unreachable or answers something unreadable.
    pub fn search(&self, query: &str, limit: i64) -> Result<Vec<Turn>, Error> {
        let items: Items =
            self.get(&format!("/api/search?q={}&limit={limit}", urlencode(query)))?;
        Ok(items.items)
    }

    /// Specific turns by id.
    ///
    /// # Errors
    /// As [`Api::search`].
    pub fn transcripts(&self, ids: &[LineId]) -> Result<Vec<Turn>, Error> {
        let joined = ids
            .iter()
            .map(LineId::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let items: Items = self.get(&format!("/api/transcripts?ids={joined}"))?;
        Ok(items.items)
    }

    /// The newest turns, or the page before `before`.
    ///
    /// # Errors
    /// As [`Api::search`].
    pub fn timeline(&self, limit: i64, before: Option<&str>) -> Result<Page, Error> {
        use std::fmt::Write as _;
        let mut path = format!("/api/timeline?limit={limit}");
        if let Some(before) = before {
            let _ = write!(path, "&before={}", urlencode(before));
        }
        self.get(&path)
    }

    /// The turns the model was least sure of.
    ///
    /// # Errors
    /// As [`Api::search`].
    pub fn review(&self, limit: i64) -> Result<Vec<Turn>, Error> {
        let items: Items = self.get(&format!("/api/review?limit={limit}"))?;
        Ok(items.items)
    }

    /// Every recorder.
    ///
    /// # Errors
    /// As [`Api::search`].
    pub fn sources(&self) -> Result<Vec<Source>, Error> {
        let sources: Sources = self.get("/api/sources")?;
        Ok(sources.items)
    }

    /// Whether the recorders are running, and until when they are not.
    ///
    /// # Errors
    /// As [`Api::search`].
    pub fn capture(&self) -> Result<Capture, Error> {
        self.get("/api/capture")
    }

    /// Every uploaded session, newest first.
    ///
    /// # Errors
    /// As [`Api::search`].
    pub fn sessions(&self) -> Result<Vec<Session>, Error> {
        let sessions: Sessions = self.get("/api/sessions")?;
        Ok(sessions.items)
    }

    /// One session's clean transcript, consecutive same-speaker turns merged.
    ///
    /// # Errors
    /// As [`Api::search`].
    pub fn session_transcript(&self, source: &str) -> Result<Export, Error> {
        self.get(&format!("/api/sessions/{}/transcript", urlencode(source)))
    }

    /// Every turn one source has, with ids for correcting.
    ///
    /// Alternates included: filtered to one source there is no double
    /// counting, and `primary` alone would drop turns another mic won.
    ///
    /// # Errors
    /// As [`Api::search`].
    pub fn source_turns(&self, source: &str, limit: i64) -> Result<Vec<Turn>, Error> {
        let found: Conversations = self.get(&format!(
            "/api/conversations?source={}&limit={limit}&gap={}",
            urlencode(source),
            f64::MAX
        ))?;
        let mut turns: Vec<Turn> = found
            .items
            .into_iter()
            .flat_map(|c| c.moments)
            .flat_map(|m| std::iter::once(m.primary).chain(m.alternates))
            .collect();
        turns.sort_by(|a, b| a.start.cmp(&b.start).then(a.id.cmp(&b.id)));
        Ok(turns)
    }

    /// A window of the stream, split at silences longer than `gap` seconds.
    /// The route's `after` and `before` are optional; without them this is
    /// `timeline`.
    ///
    /// # Errors
    /// As [`Api::search`].
    pub fn conversations(
        &self,
        after: &str,
        before: &str,
        gap: f64,
        limit: i64,
    ) -> Result<Conversations, Error> {
        self.get(&format!(
            "/api/conversations?after={}&before={}&gap={gap}&limit={limit}",
            urlencode(after),
            urlencode(before)
        ))
    }

    /// Replace a turn's text with a person's own words, which no rerun of the
    /// models can recover.
    ///
    /// # Errors
    /// As [`Api::search`]; a 400 carries the route's reason.
    pub fn correct(&self, id: LineId, text: &str) -> Result<LineId, Error> {
        let response = self
            .signed(self.agent.post(&format!("{}/api/correct", self.base)))
            .send_json(serde_json::json!({ "id": id, "text": text }))
            .map_err(|e| self.refused(&e))?;
        let body: NewId = serde_json::from_reader(response.into_reader())
            .map_err(|e| Error::Body(e.to_string()))?;
        Ok(LineId(body.new_id))
    }

    /// Say nobody spoke: the turn is hidden and its words filed as invented.
    ///
    /// # Errors
    /// As [`Api::correct`].
    pub fn no_speech(&self, id: LineId) -> Result<(), Error> {
        self.signed(self.agent.post(&format!("{}/api/no-speech", self.base)))
            .send_json(serde_json::json!({ "id": id }))
            .map_err(|e| self.refused(&e))?;
        Ok(())
    }

    /// Queue clips for transcription again. When the new words land, the
    /// machine lines are set aside and a person's stay.
    ///
    /// # Errors
    /// As [`Api::correct`]; more than a batch is a 400.
    pub fn retranscribe(&self, filenames: &[String]) -> Result<Requested, Error> {
        let response = self
            .signed(self.agent.post(&format!("{}/api/retranscribe", self.base)))
            .send_json(serde_json::json!({ "filenames": filenames }))
            .map_err(|e| self.refused(&e))?;
        serde_json::from_reader(response.into_reader()).map_err(|e| Error::Body(e.to_string()))
    }

    /// Clips whose stored transcription lost more than `min_speech_s` of
    /// measured speech to a repetition loop, most lost first.
    ///
    /// # Errors
    /// As [`Api::correct`].
    pub fn retranscribe_candidates(&self, min_speech_s: f64) -> Result<Vec<Candidate>, Error> {
        self.get(&format!("/api/retranscribe?min_speech_s={min_speech_s}"))
    }

    /// Take back [`Api::retranscribe`] for one clip still waiting: `cancelled`.
    ///
    /// # Errors
    /// As [`Api::correct`]; a finished one is a 410, since a clip keeps only its
    /// current result.
    pub fn undo_retranscribe(&self, filename: &str) -> Result<String, Error> {
        let response = self
            .signed(
                self.agent
                    .post(&format!("{}/api/retranscribe/undo", self.base)),
            )
            .send_json(serde_json::json!({ "filename": filename }))
            .map_err(|e| self.refused(&e))?;
        serde_json::from_reader(response.into_reader()).map_err(|e| Error::Body(e.to_string()))
    }

    /// The asker's tags, by name.
    ///
    /// # Errors
    /// As [`Api::search`].
    pub fn tags(&self) -> Result<Vec<Tag>, Error> {
        let tags: Tags = self.get("/api/tags")?;
        Ok(tags.items)
    }

    /// Make a tag; `color` is six hex digits.
    ///
    /// # Errors
    /// As [`Api::correct`]; a name already used is a 409.
    // dev-lint: allow-test-only a session's tags have to exist first, and the web app makes them
    pub fn create_tag(&self, name: &str, color: &str, description: &str) -> Result<Tag, Error> {
        let response = self
            .signed(self.agent.post(&format!("{}/api/tags", self.base)))
            .send_json(
                serde_json::json!({ "name": name, "color": color, "description": description }),
            )
            .map_err(|e| self.refused(&e))?;
        serde_json::from_reader(response.into_reader()).map_err(|e| Error::Body(e.to_string()))
    }

    /// Replace a session's tags, by id; none clears them.
    ///
    /// # Errors
    /// As [`Api::correct`].
    pub fn set_tags(&self, source: &str, tags: &[TagId]) -> Result<(), Error> {
        self.signed(self.agent.put(&format!(
            "{}/api/sessions/{}/tags",
            self.base,
            urlencode(source)
        )))
        .send_json(serde_json::json!({ "tags": tags }))
        .map_err(|e| self.refused(&e))?;
        Ok(())
    }

    /// Take back [`Api::no_speech`]: the turn shows again.
    ///
    /// # Errors
    /// As [`Api::correct`]; a turn not hidden as nobody spoke is a 400.
    pub fn undo_no_speech(&self, id: LineId) -> Result<(), Error> {
        self.signed(
            self.agent
                .post(&format!("{}/api/no-speech/undo", self.base)),
        )
        .send_json(serde_json::json!({ "id": id }))
        .map_err(|e| self.refused(&e))?;
        Ok(())
    }
}

/// Percent-encode all but RFC 3986 unreserved characters.
fn urlencode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            _ => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}
