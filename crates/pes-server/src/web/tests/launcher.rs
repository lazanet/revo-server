//! The `/launcher/*` registration endpoints: every status and error the
//! spec lists.

use super::*;

const ID: &str = "76561198000000042";
const KEY: &str = "A6EHv_POEL4dcN0Y50vAmWfk1jCbpQ1fHdyGZBJVMbg";

fn post_json(path: &str, body: &str) -> HttpRequest {
    HttpRequest {
        method: "POST".into(),
        body: body.into(),
        ..get(path)
    }
}

fn start_body(id: &str, key: &str) -> String {
    format!(r#"{{"steam_id":"{id}","public_key":"{key}","title":"pes2021","client":"hook-1"}}"#)
}

fn body_json(reply: &HttpResponse) -> serde_json::Value {
    assert!(
        reply.content_type.starts_with("application/json"),
        "{}",
        reply.content_type
    );
    serde_json::from_slice(&reply.body).expect("JSON")
}

fn start(app: &WebApp) -> serde_json::Value {
    let reply = app.route(&post_json("/launcher/register/start", &start_body(ID, KEY)));
    assert_eq!(
        reply.status,
        200,
        "{}",
        String::from_utf8_lossy(&reply.body)
    );
    body_json(&reply)
}

fn poll(app: &WebApp, device_code: &str) -> HttpResponse {
    app.route(&post_json(
        "/launcher/register/poll",
        &format!(r#"{{"device_code":"{device_code}"}}"#),
    ))
}

fn public_app() -> WebApp {
    let config =
        Config::from_toml("[web]\nport = 8080\npublic_url = \"https://panel.example/\"\n").unwrap();
    app_with(
        config,
        SteamVerifyMode::None,
        crate::steam_verify::FakeSteamProfileFetcher::default(),
    )
}

#[test]
fn start_answers_the_spec_fields() {
    let app = public_app();
    let body = start(&app);
    let device = body["device_code"].as_str().unwrap();
    assert_eq!(device.len(), 43);
    assert!(pes_identity::signed::b64url_decode(device).is_some());
    let user = body["user_code"].as_str().unwrap();
    assert_eq!(user.len(), 9);
    assert_eq!(user.as_bytes()[4], b'-');
    assert!(user
        .replace('-', "")
        .bytes()
        .all(|b| b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789".contains(&b)));
    assert_eq!(
        body["verify_url"],
        format!("https://panel.example/account/device?code={user}")
    );
    assert_eq!(body["expires_in"], 600);
    assert_eq!(body["interval"], 3);
    let mut keys: Vec<_> = body.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "device_code",
            "expires_in",
            "interval",
            "user_code",
            "verify_url"
        ]
    );
}

#[test]
fn start_refuses_a_bad_request() {
    let app = public_app();
    for body in [
        "",
        "not json",
        "{}",
        &start_body("abc", KEY),
        &start_body("", KEY),
        &start_body("0", KEY),
        &start_body("123456789012345678901", KEY),
        &start_body(ID, "short"),
        &start_body(ID, &KEY.replace('A', "+")),
        &format!(
            r#"{{"steam_id":"{ID}","public_key":"{KEY}","title":"pes2021","client":"{}"}}"#,
            "x".repeat(33)
        ),
        &format!(r#"{{"steam_id":"{ID}","public_key":"{KEY}","title":"PES 2021"}}"#),
        &format!(r#"{{"steam_id":{ID},"public_key":"{KEY}"}}"#),
    ] {
        let reply = app.route(&post_json("/launcher/register/start", body));
        assert_eq!(reply.status, 400, "{body}");
        assert_eq!(
            body_json(&reply),
            serde_json::json!({"error": "bad_request"})
        );
    }
}

#[test]
fn start_for_an_already_bound_key_is_409() {
    let app = public_app();
    {
        let mut identity = app.identity.lock().unwrap();
        let account = identity.create_account("alice", None).unwrap();
        identity
            .bind_launcher_key(account, ID, KEY, "hook-1", 1)
            .unwrap();
    }
    let reply = app.route(&post_json("/launcher/register/start", &start_body(ID, KEY)));
    assert_eq!(reply.status, 409);
    assert_eq!(
        body_json(&reply),
        serde_json::json!({"error": "already_bound"})
    );
    // A revoked key can register again.
    {
        let identity = &mut app.identity.lock().unwrap();
        let account = identity.account_by_username("alice").unwrap();
        let account = account.map(|a| a.id).unwrap_or(UserId(1));
        identity.revoke_all_launcher_keys(account).unwrap();
    }
    assert_eq!(
        app.route(&post_json("/launcher/register/start", &start_body(ID, KEY)))
            .status,
        200
    );
}

#[test]
fn start_is_limited_to_ten_an_hour_per_address() {
    let app = public_app();
    let mut request = post_json("/launcher/register/start", &start_body(ID, KEY));
    request.peer = Some("198.51.100.7".parse().unwrap());
    for _ in 0..10 {
        assert_eq!(app.route(&request).status, 200);
    }
    let reply = app.route(&request);
    assert_eq!(reply.status, 429);
    assert_eq!(
        body_json(&reply),
        serde_json::json!({"error": "rate_limited", "retry_after": 30})
    );
    let mut other = request.clone();
    other.peer = Some("198.51.100.8".parse().unwrap());
    assert_eq!(app.route(&other).status, 200);
}

#[test]
fn poll_is_pending_then_bound_then_names_the_account() {
    let app = public_app();
    let body = start(&app);
    let device = body["device_code"].as_str().unwrap().to_string();
    let user = body["user_code"].as_str().unwrap().replace('-', "");
    assert_eq!(
        body_json(&poll(&app, &device)),
        serde_json::json!({"status": "pending"})
    );
    let account = {
        let mut identity = app.identity.lock().unwrap();
        let account = identity.register("alice", "correct horse").unwrap();
        assert!(identity
            .settle_pending_registration(&user, "bound", Some(account))
            .unwrap());
        account
    };
    let _ = account;
    // One poll per two seconds per code: a second at once is limited.
    let again = poll(&app, &device);
    assert_eq!(again.status, 429);
    assert_eq!(
        body_json(&again),
        serde_json::json!({"error": "rate_limited", "retry_after": 2})
    );
    // Another code is not.
    let second = start(&app);
    let device2 = second["device_code"].as_str().unwrap().to_string();
    let user2 = second["user_code"].as_str().unwrap().replace('-', "");
    {
        let mut identity = app.identity.lock().unwrap();
        let alice = identity.account_by_username("alice").unwrap().unwrap().id;
        identity
            .settle_pending_registration(&user2, "bound", Some(alice))
            .unwrap();
    }
    assert_eq!(
        body_json(&poll(&app, &device2)),
        serde_json::json!({"status": "bound", "account": "alice"})
    );
}

#[test]
fn poll_says_denied() {
    let app = public_app();
    let body = start(&app);
    let user = body["user_code"].as_str().unwrap().replace('-', "");
    app.identity
        .lock()
        .unwrap()
        .settle_pending_registration(&user, "denied", None)
        .unwrap();
    assert_eq!(
        body_json(&poll(&app, body["device_code"].as_str().unwrap())),
        serde_json::json!({"status": "denied"})
    );
}

#[test]
fn poll_says_expired_for_a_lapsed_or_unknown_code() {
    let app = public_app();
    let lapsed = pes_storage_sqlite::PendingRegistration {
        device_code: pes_identity::signed::b64url_encode(&[3u8; 32]),
        user_code: "ABCDEFGH".into(),
        steam_id: ID.into(),
        public_key: KEY.into(),
        title: "pes2021".into(),
        client: "hook-1".into(),
        created: 1,
        expires: 601,
        status: "pending".into(),
        account: None,
    };
    app.identity
        .lock()
        .unwrap()
        .create_pending_registration(&lapsed)
        .unwrap();
    assert_eq!(
        body_json(&poll(&app, &lapsed.device_code)),
        serde_json::json!({"status": "expired"})
    );
    let unknown = pes_identity::signed::b64url_encode(&[4u8; 32]);
    assert_eq!(
        body_json(&poll(&app, &unknown)),
        serde_json::json!({"status": "expired"})
    );
}

#[test]
fn poll_refuses_a_bad_request() {
    let app = public_app();
    for body in [
        "",
        "{}",
        r#"{"device_code":"short"}"#,
        r#"{"device_code":5}"#,
    ] {
        let reply = app.route(&post_json("/launcher/register/poll", body));
        assert_eq!(reply.status, 400, "{body}");
        assert_eq!(
            body_json(&reply),
            serde_json::json!({"error": "bad_request"})
        );
    }
}

#[test]
fn status_reports_whether_an_id_is_linked() {
    let app = public_app();
    let ask = |app: &WebApp| {
        body_json(&app.route(&get_with_query(
            "/launcher/status",
            &format!("steam_id={ID}"),
        )))
    };
    assert_eq!(ask(&app), serde_json::json!({"registered": false}));
    {
        let mut identity = app.identity.lock().unwrap();
        let account = identity.create_account("alice", None).unwrap();
        identity
            .add_credential(account, &pes_identity::Credential::Serial(ID.into()))
            .unwrap();
    }
    assert_eq!(ask(&app), serde_json::json!({"registered": true}));
    for query in ["", "steam_id=", "steam_id=abc"] {
        let reply = app.route(&get_with_query("/launcher/status", query));
        assert_eq!(reply.status, 400, "{query}");
        assert_eq!(
            body_json(&reply),
            serde_json::json!({"error": "bad_request"})
        );
    }
}

#[test]
fn status_is_limited_to_sixty_an_hour_per_address() {
    let app = public_app();
    let mut request = get_with_query("/launcher/status", &format!("steam_id={ID}"));
    request.peer = Some("198.51.100.7".parse().unwrap());
    for _ in 0..60 {
        assert_eq!(app.route(&request).status, 200);
    }
    let reply = app.route(&request);
    assert_eq!(reply.status, 429);
    assert_eq!(body_json(&reply)["error"], "rate_limited");
}

#[test]
fn status_is_404_when_the_operator_switches_it_off() {
    let config = Config::from_toml("[launcher]\nstatus_endpoint = false\n").unwrap();
    let app = app_with(
        config,
        SteamVerifyMode::None,
        crate::steam_verify::FakeSteamProfileFetcher::default(),
    );
    let reply = app.route(&get_with_query(
        "/launcher/status",
        &format!("steam_id={ID}"),
    ));
    assert_eq!(reply.status, 404);
    // The registration endpoints are unaffected.
    assert_eq!(
        app.route(&post_json("/launcher/register/start", &start_body(ID, KEY)))
            .status,
        200
    );
}

#[test]
fn a_wrong_method_is_not_allowed_and_other_paths_are_untouched() {
    let app = public_app();
    assert_eq!(app.route(&get("/launcher/register/start")).status, 405);
    assert_eq!(app.route(&post_json("/launcher/status", "{}")).status, 405);
    assert_eq!(app.route(&get("/launcher/other")).status, 404);
}
