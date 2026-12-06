//! The Mac's sync plane. The Mac is a one-way `WireGuard` peer: it dials the
//! fleet and nothing dials back, so a window opened in the web UI reaches the
//! microphone by the Mac long-polling [`capture_route`].
//!
//! The credential is `RECALL_SYNC_TOKEN`, shared by both ends; it grants
//! nothing on the browsing plane. Routes: the capture handshake (audiod), the
//! vocabulary prompt (the runner), the live feed (recall-live), numbers for
//! the doctor, and the recorders' beats and outboxes for fleetwatch.

use audiocore::capture::{Applied, Intent};
use audiocore::work::{LiveStored, LiveTurns, Prompt};
use axum::Router;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use serde::Deserialize;
use std::sync::Arc;

/// The secret the Mac presents. Without one the plane is not mounted, so it
/// cannot answer open by accident.
pub struct Gate {
    pub expected: String,
    pub root: std::path::PathBuf,
}

const BEARER: &str = "Bearer ";

#[must_use]
pub fn bearer(header: Option<&str>) -> Option<&str> {
    header?.strip_prefix(BEARER)
}

/// The sync token on `headers`, checked, or the answer to give.
#[expect(clippy::result_large_err, reason = "the Err is the HTTP response")]
fn authorised(gate: &Gate, headers: &axum::http::HeaderMap) -> Result<(), Response> {
    let presented = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    check(bearer(presented), &gate.expected).map_err(IntoResponse::into_response)
}

/// Every sync route's gate, before anything in the request is read: a route
/// added to [`routes`] cannot forget it.
async fn require_token(
    State(gate): State<Arc<Gate>>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    if let Err(refusal) = authorised(&gate, request.headers()) {
        return refusal;
    }
    next.run(request).await
}

/// Authorise a sync request in constant time, or say what to answer.
pub fn check(presented: Option<&str>, expected: &str) -> Result<(), (StatusCode, &'static str)> {
    let ok = presented.is_some_and(|p| crate::tokens::same_token(p, expected));
    if ok {
        Ok(())
    } else {
        Err((StatusCode::UNAUTHORIZED, "bad sync token"))
    }
}

use crate::capture::{WAIT_CAP, WAIT_SLICE};

/// `POST /sync/capture`: the Mac reports what it applied and reads back the
/// intent, in one round trip. The report is recorded once, before the hang:
/// recording inside it would keep a Mac that died mid-hang looking alive.
pub async fn capture_route(State(st): State<Arc<Gate>>, body: axum::body::Bytes) -> Response {
    let Ok(body) = serde_json::from_slice::<Applied>(&body) else {
        return (StatusCode::UNPROCESSABLE_ENTITY, "bad capture report").into_response();
    };

    let root = st.root.clone();
    let reported = body.window.clone();
    // Subscribe before each derive, so no press is lost in between.
    let mut watcher = crate::capture::intent_watch();
    let mut reply = match crate::route::blocking("sync capture", move || {
        let conn = crate::work::open_write(&root)?;
        let now = chrono::Utc::now();
        crate::capture::record_reported(
            &conn,
            now,
            body.running,
            reported.as_deref(),
            &body.source_liveness,
        )?;
        Ok(Intent {
            window: crate::capture::intent_text(&conn, &crate::capture::Whose::House)?,
        })
    })
    .await
    {
        Ok(reply) => reply,
        Err(response) => return response,
    };

    let wait = body.wait.clamp(0.0, WAIT_CAP.as_secs_f64());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs_f64(wait);
    while wait > 0.0 && Some(&reply.window) == body.known_intent.as_ref() {
        let now = std::time::Instant::now();
        if now >= deadline {
            break;
        }
        // As `capture::status_route`: notified on a press, re-derived each
        // slice for changes nothing signals.
        crate::capture::wait_intent_changed(watcher, WAIT_SLICE.min(deadline - now)).await;
        watcher = crate::capture::intent_watch();
        let root = st.root.clone();
        reply = match crate::route::blocking("sync capture intent", move || {
            crate::capture::intent_text(
                &crate::work::open_write(&root)?,
                &crate::capture::Whose::House,
            )
            .map(|window| Intent { window })
        })
        .await
        {
            Ok(reply) => reply,
            Err(response) => return response,
        };
    }
    axum::Json(reply).into_response()
}

/// Authorise, then answer a read of the meaning plane.
async fn gated_read<T, F>(st: &Arc<Gate>, what: &'static str, read: F) -> Response
where
    F: FnOnce(&rusqlite::Connection) -> rusqlite::Result<T> + Send + 'static,
    T: serde::Serialize + Send + 'static,
{
    let root = st.root.clone();
    crate::route::json(what, move || read(&crate::reads::open(&root)?)).await
}

/// Which recording a prompt is for.
#[derive(serde::Deserialize)]
pub struct PromptQuery {
    source: Option<String>,
}

/// `GET /sync/vocabulary/prompt?source=<id>`: the ASR prompt for one source's
/// recordings, from its owner's names and glossary only; none for a source
/// nobody owns. Refused without a source: a prompt mixing people's would bias
/// one person's audio with another's names.
pub async fn vocabulary_prompt_route(
    State(st): State<Arc<Gate>>,
    axum::extract::Query(q): axum::extract::Query<PromptQuery>,
) -> Response {
    let Some(source) = q.source else {
        return (
            StatusCode::BAD_REQUEST,
            "say which source the prompt is for",
        )
            .into_response();
    };
    let root = st.root.clone();
    crate::route::json("sync vocabulary prompt", move || {
        let owner = crate::owners::owner_of_source(&crate::reads::open(&root)?, &source)?;
        let Some(user_id) = owner else {
            return Ok(Prompt { prompt: None });
        };
        let seen = crate::reads::open_as(&root, Some(&crate::webauth::Viewer { user_id }))?;
        Ok(Prompt {
            prompt: crate::labels::initial_prompt(&seen)?,
        })
    })
    .await
}

/// `GET /sync/devices/heartbeats`: each mic app's last beat, for fleetwatch's
/// mic check (`xinutec-infra/plan/runner/src/recorders.rs`).
pub async fn heartbeats_route(State(st): State<Arc<Gate>>) -> Response {
    gated_read(&st, "sync heartbeats", crate::devices::beats_out).await
}

/// `GET /sync/devices/outbox`: what each phone last said it still holds, for
/// fleetwatch's upload check (`xinutec-infra/mac-mini/recall_uploads.py`).
pub async fn outbox_route(State(st): State<Arc<Gate>>) -> Response {
    gated_read(&st, "sync outboxes", crate::devices::reports_out).await
}

/// The windows to measure over; no defaults, the doctor owns them.
#[derive(Deserialize)]
pub struct LiveHealthQuery {
    pub lag_since: String,
    pub window_since: String,
    pub window_until: String,
}

/// `GET /sync/live/health`: the live feed's numbers, for the doctor on the Mac.
pub async fn live_health_route(
    State(st): State<Arc<Gate>>,
    Query(q): Query<LiveHealthQuery>,
) -> Response {
    // Parsed here, so a bad bound is a 400 rather than a text comparison
    // against something that only looks like a timestamp.
    let (Some(lag_since), Some(window_since), Some(window_until)) = (
        audiocore::instant::parse(&q.lag_since),
        audiocore::instant::parse(&q.window_since),
        audiocore::instant::parse(&q.window_until),
    ) else {
        return (StatusCode::BAD_REQUEST, "unparseable window bound").into_response();
    };
    let root = st.root.clone();
    crate::route::json("sync live health", move || {
        crate::live_tier::live_health(
            &root,
            lag_since.into(),
            window_since.into(),
            window_until.into(),
        )
    })
    .await
}

/// The window `GET /sync/record/health` measures.
#[derive(Deserialize)]
pub struct RecordHealthQuery {
    pub since: String,
}

/// `GET /sync/record/health`: server faults and doubled minutes since `since`.
pub async fn record_health_route(
    State(st): State<Arc<Gate>>,
    Query(q): Query<RecordHealthQuery>,
) -> Response {
    let Some(since) = audiocore::instant::parse(&q.since) else {
        return (StatusCode::BAD_REQUEST, "unparseable window bound").into_response();
    };
    let root = st.root.clone();
    crate::route::json("sync record health", move || {
        crate::record_health::measure(&root, since.into())
    })
    .await
}

/// The window `GET /sync/heard` measures.
#[derive(Deserialize)]
pub struct HeardQuery {
    pub since: String,
    pub until: String,
}

/// `GET /sync/heard`: per device source, audio delivered and speech in it, for
/// the doctor's deaf-microphone check.
pub async fn heard_route(State(st): State<Arc<Gate>>, Query(q): Query<HeardQuery>) -> Response {
    let (Some(since), Some(until)) = (
        audiocore::instant::parse_utc(&q.since),
        audiocore::instant::parse_utc(&q.until),
    ) else {
        return (StatusCode::BAD_REQUEST, "unparseable window bound").into_response();
    };
    let root = st.root.clone();
    crate::route::json("sync heard", move || {
        crate::live_tier::heard(&root, since, until)
    })
    .await
}

/// `POST /sync/live`: the live feed. Best effort: the archive pass transcribes
/// the minute again, so a dropped push loses no word.
pub async fn live_route(State(st): State<Arc<Gate>>, body: axum::body::Bytes) -> Response {
    let Ok(body) = serde_json::from_slice::<LiveTurns>(&body) else {
        return (StatusCode::UNPROCESSABLE_ENTITY, "bad live turns").into_response();
    };
    let root = st.root.clone();
    match crate::route::blocking("sync live", move || {
        let mut conn = crate::work::open_write(&root)?;
        crate::work::ingest_live(&mut conn, &body.turns, chrono::Utc::now())
    })
    .await
    {
        Ok(stored) => axum::Json(LiveStored { stored }).into_response(),
        Err(response) => response,
    }
}

pub fn routes(gate: Arc<Gate>) -> Router {
    Router::new()
        .route("/sync/capture", post(capture_route))
        .route(
            "/sync/vocabulary/prompt",
            axum::routing::get(vocabulary_prompt_route),
        )
        .route("/sync/live", post(live_route))
        .route("/sync/live/health", axum::routing::get(live_health_route))
        .route("/sync/heard", axum::routing::get(heard_route))
        .route(
            "/sync/devices/heartbeats",
            axum::routing::get(heartbeats_route),
        )
        .route("/sync/devices/outbox", axum::routing::get(outbox_route))
        .route(
            "/sync/record/health",
            axum::routing::get(record_health_route),
        )
        .route_layer(axum::middleware::from_fn_with_state(
            gate.clone(),
            require_token,
        ))
        .with_state(gate)
}
