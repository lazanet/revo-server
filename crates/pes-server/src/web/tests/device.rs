//! The browser half of device registration and the account page's key list.

use super::*;
use pes_identity::LoginBackend as _;

const ID: &str = "76561198000000042";
const KEY: &str = "A6EHv_POEL4dcN0Y50vAmWfk1jCbpQ1fHdyGZBJVMbg";

fn start_registration(app: &WebApp, id: &str, key: &str) -> (String, String) {
    let body = format!(
        r#"{{"steam_id":"{id}","public_key":"{key}","title":"pes2021","client":"hook-1"}}"#
    );
    let reply = app.route(&HttpRequest {
        method: "POST".into(),
        body,
        ..get("/launcher/register/start")
    });
    assert_eq!(
        reply.status,
        200,
        "{}",
        String::from_utf8_lossy(&reply.body)
    );
    let json: serde_json::Value = serde_json::from_slice(&reply.body).unwrap();
    (
        json["device_code"].as_str().unwrap().to_string(),
        json["user_code"].as_str().unwrap().to_string(),
    )
}

fn poll_status(app: &WebApp, device: &str) -> serde_json::Value {
    let reply = app.route(&HttpRequest {
        method: "POST".into(),
        body: format!(r#"{{"device_code":"{device}"}}"#),
        ..get("/launcher/register/poll")
    });
    serde_json::from_slice(&reply.body).unwrap()
}

fn device_get(app: &WebApp, cookie: &str, code: &str) -> HttpResponse {
    let mut request = get_with_query("/account/device", &format!("code={code}"));
    request.cookie = cookie.to_string();
    app.route(&request)
}

fn body_of(reply: &HttpResponse) -> String {
    String::from_utf8(reply.body.clone()).unwrap()
}

/// Confirm the registration in `cookie`'s browser and return the Steam
/// redirect parameters.
fn confirm(app: &WebApp, cookie: &str, code: &str) -> HashMap<String, String> {
    let page = device_get(app, cookie, code);
    let csrf = extract_csrf(&page);
    let mut request = form(
        "/account/device/confirm",
        &[("csrf", &csrf), ("code", code)],
    );
    request.cookie = cookie.to_string();
    let reply = app.route(&request);
    assert_eq!(reply.status, 302, "{}", body_of(&reply));
    let url = location(&reply);
    form_fields(url.split_once('?').expect("a query").1)
}

fn finish(app: &WebApp, cookie: &str, params: &HashMap<String, String>, steam_id: &str) {
    let fields = assertion(&params["openid.return_to"], steam_id);
    let reply = app.route(&callback(cookie, &state_of(params), &fields));
    assert_eq!(location(&reply), "/account");
}

#[test]
fn the_page_shows_the_code_and_names_the_games_to_a_visitor() {
    let app = openid_app(FakeSteamOpenIdVerifier::answering(true));
    let (_, user) = start_registration(&app, ID, KEY);
    let page = device_get(&app, "", &user);
    assert_eq!(page.status, 200);
    let body = body_of(&page);
    assert!(body.contains(&user), "{body}");
    assert!(body.contains(ID));
    assert!(body.contains("PES 2017 to PES 2021 and FL27"));
    assert!(body.contains("PES 2021"), "the game of the request");
    assert!(body.contains("href=\"/login\""));
    assert!(!body.contains("/account/device/confirm"));
}

#[test]
fn a_bad_unknown_or_lapsed_code_is_said_so() {
    let app = openid_app(FakeSteamOpenIdVerifier::answering(true));
    assert!(body_of(&device_get(&app, "", "nope")).contains("not valid"));
    assert!(body_of(&device_get(&app, "", "ABCD-EFGH")).contains("No registration"));
    let lapsed = pes_storage_sqlite::PendingRegistration {
        device_code: pes_identity::signed::b64url_encode(&[3u8; 32]),
        user_code: "ABCDEFGH".into(),
        steam_id: ID.into(),
        public_key: KEY.into(),
        title: "pes2021".into(),
        client: String::new(),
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
    assert!(body_of(&device_get(&app, "", "abcd efgh")).contains("expired"));
}

#[test]
fn a_signed_in_player_confirms_and_the_proved_id_binds_the_key() {
    let app = openid_app(FakeSteamOpenIdVerifier::answering(true));
    let (cookie, account) = register_and_login(&app, "alice", "correcthorse");
    let (device, user) = start_registration(&app, ID, KEY);
    let page = body_of(&device_get(&app, &cookie, &user));
    assert!(page.contains("/account/device/confirm") && page.contains("Confirm"));
    let params = confirm(&app, &cookie, &user);
    // Nothing is bound until Steam has answered.
    assert!(app
        .identity
        .lock()
        .unwrap()
        .launcher_keys(account)
        .unwrap()
        .is_empty());
    finish(&app, &cookie, &params, ID);
    assert_eq!(linked_steamid(&app, account).as_deref(), Some(ID));
    let keys = app.identity.lock().unwrap().launcher_keys(account).unwrap();
    assert_eq!(keys.len(), 1);
    assert_eq!(
        (keys[0].steam_id.as_str(), keys[0].public_key.as_str()),
        (ID, KEY)
    );
    assert_eq!(keys[0].client, "hook-1");
    assert_eq!(
        poll_status(&app, &device),
        serde_json::json!({"status": "bound", "account": "alice"})
    );
    let account_html = account_page_body(&app, &cookie);
    assert!(account_html.contains("Device registered"), "{account_html}");
    assert!(account_html.contains("Signed login keys") && account_html.contains("hook-1"));
    // The signed login now has a key to verify against.
    let bound = app.identity.lock().unwrap().bound_keys(ID).unwrap();
    assert_eq!(bound.len(), 1);
    // The request is settled: the page says so and offers no confirm.
    assert!(body_of(&device_get(&app, &cookie, &user)).contains("registered"));
}

#[test]
fn a_different_proved_id_denies_the_request_and_binds_nothing() {
    let app = openid_app(FakeSteamOpenIdVerifier::answering(true));
    let (cookie, account) = register_and_login(&app, "alice", "correcthorse");
    let (device, user) = start_registration(&app, ID, KEY);
    let params = confirm(&app, &cookie, &user);
    finish(&app, &cookie, &params, "76561198000000099");
    assert_eq!(
        poll_status(&app, &device),
        serde_json::json!({"status": "denied"})
    );
    assert!(app
        .identity
        .lock()
        .unwrap()
        .launcher_keys(account)
        .unwrap()
        .is_empty());
    assert!(account_page_body(&app, &cookie).contains("Denied"));
    assert!(app
        .identity
        .lock()
        .unwrap()
        .bound_keys(ID)
        .unwrap()
        .is_empty());
}

#[test]
fn an_id_linked_to_another_account_denies_the_request() {
    let app = openid_app(FakeSteamOpenIdVerifier::answering(true));
    let (_, other) = register_and_login(&app, "bob", "correcthorse");
    app.identity
        .lock()
        .unwrap()
        .add_credential(other, &pes_identity::Credential::Serial(ID.into()))
        .unwrap();
    let (cookie, account) = register_and_login(&app, "alice", "correcthorse");
    let (device, user) = start_registration(&app, ID, KEY);
    let params = confirm(&app, &cookie, &user);
    finish(&app, &cookie, &params, ID);
    assert_eq!(
        poll_status(&app, &device),
        serde_json::json!({"status": "denied"})
    );
    assert!(app
        .identity
        .lock()
        .unwrap()
        .launcher_keys(account)
        .unwrap()
        .is_empty());
}

#[test]
fn confirming_needs_a_session_csrf_and_a_live_request() {
    let app = openid_app(FakeSteamOpenIdVerifier::answering(true));
    let (cookie, _) = register_and_login(&app, "alice", "correcthorse");
    let (_, user) = start_registration(&app, ID, KEY);
    let anonymous = app.route(&form("/account/device/confirm", &[("code", &user)]));
    assert_eq!(location(&anonymous), "/login");
    let mut bad = form(
        "/account/device/confirm",
        &[("csrf", "wrong"), ("code", &user)],
    );
    bad.cookie = cookie.clone();
    assert_eq!(app.route(&bad).status, 403);
    let page = device_get(&app, &cookie, &user);
    let csrf = extract_csrf(&page);
    let mut unknown = form(
        "/account/device/confirm",
        &[("csrf", &csrf), ("code", "ABCD-EFGH")],
    );
    unknown.cookie = cookie;
    assert!(body_of(&app.route(&unknown)).contains("expired"));
}

#[test]
fn without_steam_sign_in_the_page_points_at_the_first_login_route() {
    let app = app();
    let (cookie, _) = register_and_login(&app, "alice", "correcthorse");
    let (_, user) = start_registration(&app, ID, KEY);
    let body = body_of(&device_get(&app, &cookie, &user));
    assert!(body.contains("not enabled"), "{body}");
    assert!(!body.contains("/account/device/confirm"));
}

#[test]
fn the_sixth_key_is_refused() {
    let app = openid_app(FakeSteamOpenIdVerifier::answering(true));
    let (cookie, account) = register_and_login(&app, "alice", "correcthorse");
    for i in 0..5u8 {
        let key =
            pes_identity::signed::b64url_encode(&pes_identity::signed::public_key_of(&[i + 1; 32]));
        app.identity
            .lock()
            .unwrap()
            .bind_launcher_key(account, ID, &key, "pc", 1)
            .unwrap();
    }
    let (device, user) = start_registration(&app, ID, KEY);
    let params = confirm(&app, &cookie, &user);
    finish(&app, &cookie, &params, ID);
    assert_eq!(
        poll_status(&app, &device),
        serde_json::json!({"status": "denied"})
    );
    assert_eq!(
        app.identity
            .lock()
            .unwrap()
            .active_launcher_keys(account)
            .unwrap(),
        5
    );
}

#[test]
fn revoke_and_reset_all_end_keys_at_once() {
    let app = openid_app(FakeSteamOpenIdVerifier::answering(true));
    let (cookie, account) = register_and_login(&app, "alice", "correcthorse");
    for i in 0..2u8 {
        let key =
            pes_identity::signed::b64url_encode(&pes_identity::signed::public_key_of(&[i + 1; 32]));
        app.identity
            .lock()
            .unwrap()
            .bind_launcher_key(account, ID, &key, &format!("pc{i}"), 1)
            .unwrap();
    }
    let page = account_page_response(&app, &cookie);
    let csrf = extract_csrf(&page);
    let html = body_of(&page);
    assert!(html.contains("pc0") && html.contains("pc1") && html.contains("Reset all"));
    let first = app.identity.lock().unwrap().launcher_keys(account).unwrap()[0].id;
    let mut revoke = form(
        "/account/keys/revoke",
        &[("csrf", &csrf), ("key", &first.to_string())],
    );
    revoke.cookie = cookie.clone();
    let reply = app.route(&revoke);
    assert!(body_of(&reply).contains("Key revoked"));
    assert_eq!(
        app.identity.lock().unwrap().bound_keys(ID).unwrap().len(),
        1
    );
    // A wrong token is refused, and another account's key id changes nothing.
    let mut bad = form("/account/keys/reset", &[("csrf", "wrong")]);
    bad.cookie = cookie.clone();
    assert_eq!(app.route(&bad).status, 403);
    let mut reset = form("/account/keys/reset", &[("csrf", &csrf)]);
    reset.cookie = cookie.clone();
    assert!(body_of(&app.route(&reset)).contains("revoked"));
    assert!(app
        .identity
        .lock()
        .unwrap()
        .bound_keys(ID)
        .unwrap()
        .is_empty());
    assert!(account_page_body(&app, &cookie).contains("Revoked"));
}

#[test]
fn the_account_page_says_which_games_the_keys_are_for() {
    let app = openid_app(FakeSteamOpenIdVerifier::answering(true));
    let (cookie, _) = register_and_login(&app, "alice", "correcthorse");
    let html = account_page_body(&app, &cookie);
    assert!(html.contains("Signed login keys"), "{html}");
    assert!(html.contains("Applies to: PES 2017 to PES 2021 and FL27"));
}
