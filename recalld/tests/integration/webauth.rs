//! The SSO gate; each test is named for the attack it stands against.

use recalld::webauth::{
    Config, Session, accepts_device_token, authorize_url, make_session_cookie, make_state,
    read_session_cookie, read_state, renewed_session_cookie, requires_session, validate_return_to,
};
use std::collections::{HashMap, HashSet};

const SECRET: &str = "test-secret-not-a-real-one";
const NOW: i64 = 1_788_000_000;

fn session() -> Session {
    Session {
        user_id: "user".into(),
        display_name: "Oskar".into(),
    }
}

fn cfg(device_token: Option<&str>) -> Config {
    Config {
        session_secret: SECRET.into(),
        client_id: "cid".into(),
        client_secret: "csec".into(),
        nc_base_url: "https://dash.example.org".into(),
        nc_internal_url: "https://dash.example.org".into(),
        redirect_uri: "http://10.100.0.2:8000/auth/callback".into(),
        allowed_users: ["user".to_owned()].into(),
        device_token: device_token.map(str::to_owned),
    }
}

#[test]
fn a_cookie_round_trips_and_carries_the_identity() {
    let token = make_session_cookie(SECRET, &session(), NOW).expect("sign");
    let back = read_session_cookie(SECRET, Some(&token), NOW).expect("verify");
    assert_eq!(back, session());
}

#[test]
fn a_forged_or_tampered_cookie_is_refused() {
    // The client carries its identity: the MAC is the only check.
    let token = make_session_cookie(SECRET, &session(), NOW).expect("sign");

    // Signed with a different secret.
    assert_eq!(read_session_cookie("other-secret", Some(&token), NOW), None);

    // Payload edited, MAC left alone.
    let (payload, mac) = token.split_once('.').expect("shape");
    let mut edited = payload.to_owned();
    edited.pop();
    edited.push('X');
    assert_eq!(
        read_session_cookie(SECRET, Some(&format!("{edited}.{mac}")), NOW),
        None
    );

    // Broken input is refused, without a panic.
    for bad in ["", ".", "no-dot", "a.b", "....", "𝕒.𝕓"] {
        assert_eq!(read_session_cookie(SECRET, Some(bad), NOW), None, "{bad}");
    }
    assert_eq!(read_session_cookie(SECRET, None, NOW), None);
}

#[test]
fn a_cookie_expires_and_a_state_expires_much_sooner() {
    let cookie = make_session_cookie(SECRET, &session(), NOW).expect("sign");
    let state = make_state(SECRET, Some("/timeline"), NOW).expect("sign");

    let a_month = 30 * 24 * 60 * 60;
    assert!(read_session_cookie(SECRET, Some(&cookie), NOW + a_month - 1).is_some());
    assert_eq!(
        read_session_cookie(SECRET, Some(&cookie), NOW + a_month + 1),
        None
    );

    // The state is a one-shot login nonce, not a session: minutes, not days.
    assert!(read_state(SECRET, &state, NOW + 9 * 60).is_some());
    assert_eq!(read_state(SECRET, &state, NOW + 11 * 60), None);
}

/// A browser's URL parser drops tabs and newlines and folds `\` to `/`:
/// `/\t/evil` is `//evil`. So the check is where that parser lands.
#[test]
fn every_accepted_return_to_resolves_to_this_site() {
    let site = url::Url::parse("https://recall.example/").unwrap();
    for attempt in [
        "/\t/evil.example",
        "/\n/evil.example",
        "/\r/evil.example",
        "/\\evil.example",
        "/\t\\evil.example",
        "/ /evil.example",
        "/sessions/42",
    ] {
        let dest = validate_return_to(Some(attempt));
        let landed = site.join(&dest).unwrap();
        assert_eq!(
            landed.host_str(),
            Some("recall.example"),
            "{attempt:?} was let through as {dest:?}"
        );
    }
}

#[test]
fn a_crafted_return_to_cannot_turn_sign_in_into_an_open_redirect() {
    // Anything that could leave the origin becomes "/"; `//host` looks local.
    for hostile in [
        "//evil.example.com",
        "https://evil.example.com",
        "http://evil.example.com",
        "javascript:alert(1)",
        "",
    ] {
        assert_eq!(validate_return_to(Some(hostile)), "/", "{hostile}");
    }
    assert_eq!(validate_return_to(None), "/");
    assert_eq!(validate_return_to(Some("/sessions/42")), "/sessions/42");

    // The state carries the sanitised target.
    let state = make_state(SECRET, Some("//evil.example.com"), NOW).expect("sign");
    assert_eq!(read_state(SECRET, &state, NOW).as_deref(), Some("/"));
}

#[test]
fn the_browsing_plane_is_gated_and_the_recording_plane_is_not() {
    // Gated: everything under /api/* that a person drives.
    for (m, p) in [
        ("GET", "/api/timeline"),
        ("GET", "/api/search"),
        ("POST", "/api/correct"),
        ("DELETE", "/api/vocabulary/1"),
    ] {
        assert!(requires_session(m, p), "{m} {p} must require a session");
    }

    // Open: a device cannot sign in.
    for (m, p) in [
        ("GET", "/api/capture"),
        ("GET", "/api/sources"),
        ("POST", "/api/capture/record"),
        ("POST", "/api/capture/stop"),
        ("POST", "/api/capture/pause"),
        ("POST", "/api/capture/unpause"),
        ("POST", "/api/log"),
        ("POST", "/api/devices/outbox"),
        ("POST", "/api/devices/heartbeat"),
    ] {
        assert!(!requires_session(m, p), "{m} {p} must stay login-free");
    }

    // Not gated: /sync/* (its own bearer), static assets and the OAuth routes.
    for (m, p) in [
        ("GET", "/sync/jobs"),
        ("GET", "/auth/callback"),
        ("GET", "/"),
        ("GET", "/index.html"),
    ] {
        assert!(!requires_session(m, p), "{m} {p}");
    }
}

#[test]
fn the_exemption_is_per_method_not_per_path() {
    // `GET /api/capture` is the iOS app's long-poll and is open; other methods on
    // the same path are gated.
    assert!(!requires_session("GET", "/api/capture"));
    assert!(requires_session("POST", "/api/capture"));
    assert!(requires_session("DELETE", "/api/capture"));
    // Case is normalised, so a lowercase verb cannot slip past the set.
    assert!(!requires_session("get", "/api/capture"));
}

#[test]
fn a_device_token_opens_exactly_one_route_and_no_other() {
    let c = cfg(Some("device-secret"));
    let bearer = Some("Bearer device-secret");

    assert!(accepts_device_token("POST", "/api/sessions"));
    assert!(c.presents_device_token("POST", "/api/sessions", bearer));

    // A phone that can upload a recording still cannot read the transcripts.
    for (m, p) in [
        ("GET", "/api/timeline"),
        ("GET", "/api/search"),
        ("GET", "/api/sessions"),
        ("POST", "/api/correct"),
    ] {
        assert!(!accepts_device_token(m, p), "{m} {p}");
        assert!(!c.presents_device_token(m, p, bearer), "{m} {p}");
    }

    // Wrong token, malformed header, and no header at all.
    assert!(!c.presents_device_token("POST", "/api/sessions", Some("Bearer wrong")));
    assert!(!c.presents_device_token("POST", "/api/sessions", Some("device-secret")));
    assert!(!c.presents_device_token("POST", "/api/sessions", None));

    // Unconfigured means the plane does not exist, not "any token".
    assert!(!cfg(None).presents_device_token("POST", "/api/sessions", bearer));
}

#[test]
fn the_allowlist_narrows_who_may_enter_after_a_valid_sign_in() {
    // A valid Nextcloud sign-in is not enough once an allowlist is set.
    let mut c = cfg(None);
    c.allowed_users = ["user".to_owned()].into_iter().collect();
    assert!(c.permits("user"));
    assert!(!c.permits("someone-else"));

    // Empty admits nobody: a setting meant to keep people out must not open
    // the door when it is blank.
    c.allowed_users = HashSet::new();
    assert!(!c.permits("anyone"));
}

#[test]
fn a_blank_allowlist_admits_nobody_rather_than_everyone() {
    let read = |value: &'static str| {
        recalld::webauth::Config::from_env(&|key| match key {
            "RECALL_SESSION_SECRET" => Some(SECRET.to_owned()),
            "NC_CLIENT_ID" => Some("cid".to_owned()),
            "NC_CLIENT_SECRET" => Some("csec".to_owned()),
            "RECALL_ALLOWED_USERS" => Some(value.to_owned()),
            _ => None,
        })
        .expect("a whole gate")
    };
    for blank in ["", " , "] {
        assert!(!read(blank).permits("anyone"), "{blank:?}");
    }
    assert!(read("a, b").permits("b"));
}

#[test]
fn a_partial_oauth_configuration_leaves_the_gate_off_rather_than_broken() {
    // Half a gate would refuse everyone.
    let required = [
        ("RECALL_SESSION_SECRET", SECRET),
        ("NC_CLIENT_ID", "cid"),
        ("NC_CLIENT_SECRET", "csec"),
    ];
    let env = |vars: &HashMap<&str, &str>| {
        let owned: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |k: &str| owned.get(k).cloned()
    };

    let full: HashMap<&str, &str> = required.into_iter().collect();
    assert!(Config::from_env(&env(&full)).is_some());

    for (missing, _) in required {
        let mut partial = full.clone();
        partial.remove(missing);
        assert!(
            Config::from_env(&env(&partial)).is_none(),
            "missing {missing}"
        );
    }

    // Present but empty counts as missing.
    let mut blank = full.clone();
    blank.insert("NC_CLIENT_SECRET", "");
    assert!(Config::from_env(&env(&blank)).is_none());
}

#[test]
fn the_authorize_url_carries_the_state_and_escapes_its_parameters() {
    let url = authorize_url(&cfg(None), "st/ate+value");
    assert!(url.starts_with("https://dash.example.org/index.php/apps/oauth2/authorize?"));
    assert!(url.contains("client_id=cid"));
    assert!(url.contains("response_type=code"));
    // Escaped, so `&` cannot inject a parameter.
    assert!(url.contains("redirect_uri=http%3A%2F%2F10.100.0.2%3A8000%2Fauth%2Fcallback"));
    assert!(url.contains("state=st%2Fate%2Bvalue"));
}

/// Tokens the Python sign-in minted with `SECRET` at `NOW`: they pin the
/// format, whose change would sign everyone out.
#[test]
fn a_cookie_minted_by_the_python_verifies_here() {
    const PY_COOKIE: &str = concat!(
        "eyJleHAiOjE3ODg2MDQ4MDAsIm5hbWUiOiJPc2thciIsInVpZCI6InVzZXIifQ",
        ".7fjekMYy1v39uIibrzrGG2vuGOJVwJ3PocatcUsasrk"
    );
    const PY_STATE: &str = concat!(
        "eyJleHAiOjE3ODgwMDA2MDAsInJ0IjoiL3Nlc3Npb25zLzQyIn0",
        ".iM4AGYnF9m9OnOi-5QAyidaObrZKQubhY7RLgafpuGE"
    );

    let s = read_session_cookie(SECRET, Some(PY_COOKIE), NOW)
        .expect("the Python's cookie must verify here");
    assert_eq!(s.user_id, "user");
    assert_eq!(s.display_name, "Oskar");

    assert_eq!(
        read_state(SECRET, PY_STATE, NOW).as_deref(),
        Some("/sessions/42")
    );

    // The other direction: this mints the same bytes — at the moment that gives
    // the Python's cookie its expiry (1 788 604 800) under a month's lifetime.
    let minted_at = 1_788_604_800 - 30 * 24 * 60 * 60;
    let ours = make_session_cookie(SECRET, &session(), minted_at).expect("sign");
    assert_eq!(
        ours, PY_COOKIE,
        "the token encoding drifted from the Python's"
    );
}

// --- the OAuth exchange, against a stub Nextcloud server -----------------------
//
// Not a mocked client: the request shape and the parsing are what is likely
// wrong, and a mock would echo the expectation.

use axum::Router;
use axum::routing::{get, post};
use recalld::webauth::{AuthError, StateMatched, exchange_code, fetch_userinfo, server_call};
use std::net::SocketAddr;

/// Serve `routes` on an ephemeral port and return its base URL.
async fn serve(routes: Router) -> String {
    let listener = tokio::net::TcpListener::bind::<SocketAddr>("127.0.0.1:0".parse().unwrap())
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        axum::serve(listener, routes).await.expect("serve");
    });
    format!("http://{addr}")
}

fn at(base: &str) -> Config {
    let mut c = cfg(None);
    base.clone_into(&mut c.nc_base_url);
    base.clone_into(&mut c.nc_internal_url);
    c
}

#[tokio::test]
async fn a_code_is_exchanged_for_a_token_and_the_user_is_resolved() {
    let app = Router::new()
        .route(
            "/index.php/apps/oauth2/api/v1/token",
            post(|body: String| async move {
                // Every field Nextcloud needs; a missing client_secret would
                // 400 in production.
                for field in [
                    "grant_type=authorization_code",
                    "code=the-code",
                    "client_id=cid",
                    "client_secret=csec",
                ] {
                    assert!(body.contains(field), "form missing {field}: {body}");
                }
                axum::Json(serde_json::json!({"access_token": "tok-123"}))
            }),
        )
        .route(
            "/ocs/v2.php/cloud/user",
            get(|headers: axum::http::HeaderMap| async move {
                // OCS refuses a request without its marker header, and the
                // bearer identifies the user.
                assert_eq!(headers.get("authorization").unwrap(), "Bearer tok-123");
                assert_eq!(headers.get("ocs-apirequest").unwrap(), "true");
                axum::Json(serde_json::json!({
                    "ocs": {"data": {"id": "user", "displayname": "Oskar"}}
                }))
            }),
        );
    let base = serve(app).await;
    let c = at(&base);

    let token = tokio::task::spawn_blocking({
        let c = c.clone();
        move || {
            let proof = StateMatched::check("s", "s").expect("a matching state");
            exchange_code(&c, "the-code", proof)
        }
    })
    .await
    .unwrap()
    .expect("exchange");
    assert_eq!(token, "tok-123");

    let session = tokio::task::spawn_blocking(move || fetch_userinfo(&c, &token))
        .await
        .unwrap()
        .expect("userinfo");
    assert_eq!(session.user_id, "user");
    assert_eq!(session.display_name, "Oskar");
}

#[tokio::test]
async fn a_response_missing_what_it_must_carry_is_an_error_not_an_empty_identity() {
    // A blank id would sign someone in as "".
    let app = Router::new()
        .route(
            "/index.php/apps/oauth2/api/v1/token",
            // The body is read: closing with it unread resets the connection,
            // and on macOS ureq then fails with EINVAL (12 of 4,400 calls;
            // 0 with the body read, #1480).
            post(|_form: String| async { axum::Json(serde_json::json!({"token_type": "Bearer"})) }),
        )
        .route(
            "/ocs/v2.php/cloud/user",
            get(|| async { axum::Json(serde_json::json!({"ocs": {"data": {"id": ""}}})) }),
        );
    let base = serve(app).await;
    let c = at(&base);

    let e = tokio::task::spawn_blocking({
        let c = c.clone();
        move || {
            exchange_code(
                &c,
                "x",
                StateMatched::check("s", "s").expect("a matching state"),
            )
        }
    })
    .await
    .unwrap()
    .expect_err("must reject a token-less response");
    assert!(matches!(e, AuthError::Malformed(_)), "{e}");

    let e = tokio::task::spawn_blocking(move || fetch_userinfo(&c, "tok"))
        .await
        .unwrap()
        .expect_err("must reject an id-less response");
    assert!(matches!(e, AuthError::Malformed(_)), "{e}");
}

#[tokio::test]
async fn a_user_with_no_display_name_falls_back_to_their_id() {
    // An empty display name falls back to the id.
    let app = Router::new().route(
        "/ocs/v2.php/cloud/user",
        get(|| async {
            axum::Json(serde_json::json!({"ocs": {"data": {"id": "user", "displayname": ""}}}))
        }),
    );
    let base = serve(app).await;
    let c = at(&base);
    let s = tokio::task::spawn_blocking(move || fetch_userinfo(&c, "tok"))
        .await
        .unwrap()
        .expect("userinfo");
    assert_eq!(s.display_name, "user");
}

#[test]
fn an_internal_url_is_called_but_the_public_host_is_presented() {
    // Nextcloud checks trusted domains, so an in-cluster call presents the public
    // host.
    let mut c = cfg(None);
    c.nc_base_url = "https://dash.example.org".into();
    c.nc_internal_url = "http://nextcloud.svc.cluster.local".into();
    let (url, host) = server_call(&c, "/ocs/v2.php/cloud/user");
    assert_eq!(
        url,
        "http://nextcloud.svc.cluster.local/ocs/v2.php/cloud/user"
    );
    assert_eq!(host.as_deref(), Some("dash.example.org"));

    // When they are the same there is nothing to spoof, so no header is set.
    c.nc_internal_url = c.nc_base_url.clone();
    let (url, host) = server_call(&c, "/x");
    assert_eq!(url, "https://dash.example.org/x");
    assert_eq!(host, None);
}

// --- the gate, through a real router -------------------------------------------

use axum::body::Body;
use axum::http::Request;
use recalld::webauth::{COOKIE_NAME, GateState, gate, routes};
use std::sync::Arc;
use tower::ServiceExt;

/// The gate over one protected and one open route, applied as in production.
fn gated(c: Config) -> Router {
    let st = GateState {
        cfg: Arc::new(c),
        now: Arc::new(|| NOW),
        recorders: None,
    };
    Router::new()
        .route("/api/timeline", get(|| async { "the archive" }))
        .route("/api/capture", get(|| async { "pause state" }))
        .merge(routes(st.clone()))
        .layer(axum::middleware::from_fn_with_state(st, gate))
}

async fn status(app: &Router, req: Request<Body>) -> axum::http::StatusCode {
    app.clone().oneshot(req).await.expect("call").status()
}

#[tokio::test]
async fn the_gate_refuses_the_archive_without_a_session_and_lets_the_pause_through() {
    let app = gated(cfg(None));

    // No session, no transcripts.
    assert_eq!(
        status(
            &app,
            Request::get("/api/timeline").body(Body::empty()).unwrap()
        )
        .await,
        401
    );

    // ...while the recording plane stays reachable, because a phone cannot log in.
    assert_eq!(
        status(
            &app,
            Request::get("/api/capture").body(Body::empty()).unwrap()
        )
        .await,
        200
    );

    // A valid cookie opens the archive.
    let token = make_session_cookie(SECRET, &session(), NOW).expect("sign");
    assert_eq!(
        status(
            &app,
            Request::get("/api/timeline")
                .header("cookie", format!("{COOKIE_NAME}={token}"))
                .body(Body::empty())
                .unwrap()
        )
        .await,
        200
    );
}

#[tokio::test]
async fn a_signed_in_user_outside_the_allowlist_is_forbidden_not_unauthenticated() {
    // 403, not 401, which would loop through Nextcloud.
    let mut c = cfg(None);
    c.allowed_users = ["someone-else".to_owned()].into_iter().collect();
    let token = make_session_cookie(SECRET, &session(), NOW).expect("sign");
    assert_eq!(
        status(
            &gated(c),
            Request::get("/api/timeline")
                .header("cookie", format!("{COOKIE_NAME}={token}"))
                .body(Body::empty())
                .unwrap()
        )
        .await,
        403
    );
}

#[tokio::test]
async fn a_device_token_opens_its_route_through_the_middleware_and_no_other() {
    // One person allowed: the shared token speaks for them.
    let mut c = cfg(Some("device-secret"));
    c.allowed_users = ["user".to_owned()].into();
    let st = GateState {
        cfg: Arc::new(c),
        now: Arc::new(|| NOW),
        recorders: None,
    };
    let app = Router::new()
        .route("/api/sessions", post(|| async { "uploaded" }))
        .route("/api/timeline", get(|| async { "the archive" }))
        .layer(axum::middleware::from_fn_with_state(st, gate));

    assert_eq!(
        status(
            &app,
            Request::post("/api/sessions")
                .header("authorization", "Bearer device-secret")
                .body(Body::empty())
                .unwrap()
        )
        .await,
        200
    );
    // The same credential must not read transcripts.
    assert_eq!(
        status(
            &app,
            Request::get("/api/timeline")
                .header("authorization", "Bearer device-secret")
                .body(Body::empty())
                .unwrap()
        )
        .await,
        401
    );
}

#[tokio::test]
async fn the_callback_rejects_a_forged_state_before_making_any_network_call() {
    // Nothing listens on the configured port: a 403 shows no call was made.
    let mut c = cfg(None);
    c.nc_internal_url = "http://127.0.0.1:1".into();
    let app = gated(c);

    assert_eq!(
        status(
            &app,
            Request::get("/auth/callback?code=x&state=forged")
                .body(Body::empty())
                .unwrap()
        )
        .await,
        403
    );
    // No state at all is the same refusal.
    assert_eq!(
        status(
            &app,
            Request::get("/auth/callback?code=x")
                .body(Body::empty())
                .unwrap()
        )
        .await,
        403
    );
}

#[tokio::test]
async fn login_redirects_to_nextcloud_and_the_cookie_it_later_sets_is_httponly() {
    let app = gated(cfg(None));
    let resp = app
        .clone()
        .oneshot(
            Request::get("/login?return_to=/sessions/42")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("call");
    assert_eq!(resp.status(), 302);
    let location = resp.headers().get("location").unwrap().to_str().unwrap();
    assert!(location.starts_with("https://dash.example.org/index.php/apps/oauth2/authorize?"));
    assert!(location.contains("state="));

    // Logout clears the cookie on the path it was set on.
    let resp = app
        .oneshot(Request::post("/logout").body(Body::empty()).unwrap())
        .await
        .expect("call");
    let cookie = resp.headers().get("set-cookie").unwrap().to_str().unwrap();
    assert!(cookie.contains("Max-Age=0"), "{cookie}");
    assert!(cookie.contains("Path=/"), "{cookie}");
    // recall is https-only behind the front door (#1799), so the cookie is
    // Secure, and logout shares login's attributes.
    assert!(cookie.contains("Secure"), "{cookie}");
    // What the app kept to read offline goes with the session.
    let cleared = resp
        .headers()
        .get("clear-site-data")
        .map(|v| v.to_str().unwrap());
    assert_eq!(cleared, Some(r#""cache", "storage""#));
}

/// `/api/me` is the SPA's login probe; its shape is what the app reads.
#[tokio::test]
async fn me_answers_with_the_identity_the_cookie_carries() {
    let app = gated(cfg(None));
    let token = make_session_cookie(SECRET, &session(), NOW).expect("sign");

    let response = app
        .clone()
        .oneshot(
            Request::get("/api/me")
                .header("cookie", format!("{COOKIE_NAME}={token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("call");

    assert_eq!(response.status(), 200);
    let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .expect("body");
    let json: serde_json::Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(json["userId"], session().user_id);
    assert_eq!(json["displayName"], session().display_name);
}

#[tokio::test]
async fn me_without_a_session_is_refused_rather_than_anonymous() {
    // No session: 401, not an empty identity.
    let app = gated(cfg(None));

    assert_eq!(
        status(&app, Request::get("/api/me").body(Body::empty()).unwrap()).await,
        401
    );
}

/// Login CSRF (RFC 6749 §10.12): a state this server signed, fetched by
/// someone else's browser from /login, is refused without this browser's
/// pending cookie; with it, the callback goes on to Nextcloud.
#[tokio::test]
async fn a_valid_state_from_another_browser_is_refused() {
    // Nothing listens on the configured port: a 403 shows no call was made, a
    // 502 that the state was accepted and the exchange attempted.
    let mut c = cfg(None);
    c.nc_internal_url = "http://127.0.0.1:1".into();
    let app = gated(c);

    let resp = app
        .clone()
        .oneshot(Request::get("/login").body(Body::empty()).unwrap())
        .await
        .expect("call");
    let location = resp.headers().get("location").unwrap().to_str().unwrap();
    let state = url::Url::parse(location)
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == "state")
        .map(|(_, v)| v.into_owned())
        .expect("a state");
    let pending = resp
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with("recall_signin="))
        .expect("login sets the pending cookie")
        .to_owned();
    assert!(pending.contains("HttpOnly"), "{pending}");
    let carried = pending.split(';').next().unwrap().to_owned();

    let callback = format!("/auth/callback?code=x&state={state}");
    let without = Request::get(&callback).body(Body::empty()).unwrap();
    assert_eq!(status(&app, without).await, 403);

    let with = Request::get(&callback)
        .header("cookie", carried)
        .body(Body::empty())
        .unwrap();
    assert_eq!(status(&app, with).await, 502);
}

/// The proof `exchange_code` demands is made only by a present `state` equal to
/// the one the browser carries.
#[test]
fn the_proof_is_made_only_by_a_present_matching_state() {
    assert!(StateMatched::check("n0nce", "n0nce").is_some());
    assert!(StateMatched::check("", "").is_none());
    assert!(StateMatched::check("", "n0nce").is_none());
    assert!(StateMatched::check("nonce", "n0nce").is_none());
    assert!(StateMatched::check("n0nc", "n0nce").is_none());
}

#[test]
fn a_used_session_lasts_a_month_from_its_last_use() {
    const DAY: i64 = 24 * 60 * 60;
    let token = make_session_cookie(SECRET, &session(), NOW).expect("sign");
    // Fresh: nothing to re-mint.
    assert_eq!(renewed_session_cookie(SECRET, Some(&token), NOW), None);
    // Used 25 days later: re-minted, and good for a month from then.
    let later = NOW + 25 * DAY;
    let fresh = renewed_session_cookie(SECRET, Some(&token), later).expect("renewed");
    assert_eq!(
        read_session_cookie(SECRET, Some(&fresh), later + 29 * DAY),
        Some(session())
    );
    // Forged, expired or absent: never re-minted.
    assert_eq!(
        renewed_session_cookie("other-secret", Some(&token), later),
        None
    );
    assert_eq!(
        renewed_session_cookie(SECRET, Some(&token), NOW + 31 * DAY),
        None
    );
    assert_eq!(renewed_session_cookie(SECRET, None, later), None);
}
