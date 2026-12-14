//! The login service, checked against the recorded session.
//!
//! `corpus/login/captured-fb-pes6.json` was captured from the recorded session,
//! with the account and profile its `_provisioning` block records. Our side
//! is built from those values rather than from the captured bytes, so
//! agreement means something. The capture itself is not kept in this
//! repository; see `tests/support/mod.rs`.

use std::sync::OnceLock;

use pes_era_fixedbinary::ids;
use pes_era_fixedbinary::{login, profile_list_body, Pes6Profile};
use pes_proto::Packet;
use pes_runtime::RequestKey;
use pes_runtime::{PacketBuf, TitleProfile};
use pes_world::ids::{ProfileId, UserId};
use pes_world::model::{Name, Profile};

#[path = "support/mod.rs"]
mod support;

type Capture = (String, Vec<(u16, Vec<u8>)>);

fn captured(name: &str) -> Option<Vec<(u16, Vec<u8>)>> {
    static PARSED: OnceLock<Option<Vec<Capture>>> = OnceLock::new();
    let all = PARSED.get_or_init(parse_corpus).as_ref()?;
    Some(
        all.iter()
            // Captures are keyed by a label ending in the request id; tests
            // name the request id alone. A later probe of the same id
            // supersedes an earlier one.
            .rev()
            .find(|(n, _)| n == name || n.rsplit('_').next() == Some(name))
            .unwrap_or_else(|| panic!("no capture named {name}"))
            .1
            .clone(),
    )
}

fn parse_corpus() -> Option<Vec<Capture>> {
    let text = support::capture("login/captured-fb-pes6.json")?;
    let mut out: Vec<Capture> = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_suffix("\": {") {
            if let Some(name) = rest.strip_prefix('"') {
                inside = !name.starts_with('_');
                if inside {
                    out.push((name.to_string(), Vec::new()));
                }
            }
            continue;
        }
        if !inside {
            continue;
        }
        if let Some(rest) = t.strip_prefix("\"id\": ") {
            let id: u16 = rest.trim_end_matches(',').parse().expect("id");
            out.last_mut().unwrap().1.push((id, Vec::new()));
        }
        if let Some(rest) = t.strip_prefix("\"body\": \"") {
            let hex = rest.trim_end_matches(&['"', ','][..]);
            let bytes = (0..hex.len() / 2)
                .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).expect("hex"))
                .collect();
            out.last_mut()
                .unwrap()
                .1
                .last_mut()
                .expect("id before body")
                .1 = bytes;
        }
    }
    Some(out)
}

fn direct(id: u16) -> Vec<(u16, Vec<u8>)> {
    let mut out = PacketBuf::new();
    let handled = Pes6Profile::new().handle_directly(
        &Packet {
            id,
            count: 1,
            body: vec![],
        },
        &mut out,
    );
    assert!(
        handled,
        "{id:#06x} must be answered without touching the World"
    );
    out.iter().map(|(i, b)| (i, b.to_vec())).collect()
}

#[test]
fn every_fixed_reply_matches_the_captured_bytes() {
    for (name, request) in [
        ("3001", 0x3001u16),
        // `0x3050` is left out: the client reads 75 bytes with a date at 26
        // (READ, `0xb76cb0`), where the recorded session sent 71 zero bytes.
        ("3060", 0x3060),
        ("3089", 0x3089),
        ("3090", 0x3090),
        ("3100", 0x3100),
        ("3120", 0x3120),
    ] {
        let Some(want) = captured(name) else { return };
        assert_eq!(
            direct(request),
            want,
            "{name} diverged from the captured bytes"
        );
    }
}

/// `0x3070` used to be a fixed reply and is now served from the World, so a
/// PES6 profile with recorded matches gets its history. The captured answer
/// (`0x3071`, `0x3073`, no rows) is still what a profile with none receives.
#[test]
fn match_results_with_none_recorded_still_match_the_captured_bytes() {
    use pes_world::command::Message;
    use pes_world::ids::ProfileId;
    use pes_world::records::{PlayerRecord, RecordView};

    let Some(want) = captured("3070") else { return };
    let mut out = PacketBuf::new();
    Pes6Profile::new().render(
        &Message::PlayerRecord(Box::new(PlayerRecord {
            view: RecordView::MatchResults,
            profile: ProfileId(1),
            name: String::new(),
            stats: Default::default(),
            rank: 0,
            matches: Vec::new(),
            names: Vec::new(),
        })),
        &mut out,
    );
    let got: Vec<(u16, Vec<u8>)> = out.iter().map(|(i, b)| (i, b.to_vec())).collect();
    assert_eq!(got, want);
}

/// `0x308a` used to be a fixed reply and is now served from the World, so a
/// profile that uploaded settings can get them back. The captured answer is
/// still what a profile with none stored receives, so this checks the same
/// bytes on the path they now travel.
#[test]
fn asking_for_settings_with_none_stored_still_matches_the_captured_bytes() {
    use pes_world::command::Message;
    use pes_world::ids::ProfileId;

    let mut out = PacketBuf::new();
    Pes6Profile::new().render(
        &Message::Settings {
            profile: ProfileId(1),
            blobs: Vec::new(),
        },
        &mut out,
    );
    let sent: Vec<(u16, Vec<u8>)> = out.iter().map(|(i, b)| (i, b.to_vec())).collect();
    let Some(want) = captured("308a") else { return };
    assert_eq!(sent, want);
}

/// And a profile that uploaded both gets them back, on the id it sent them with.
#[test]
fn stored_settings_come_back_on_the_id_they_were_uploaded_with() {
    use pes_world::command::Message;
    use pes_world::ids::ProfileId;

    let mut out = PacketBuf::new();
    Pes6Profile::new().render(
        &Message::Settings {
            profile: ProfileId(0x1234),
            blobs: vec![vec![1, 2, 3], vec![4, 5]],
        },
        &mut out,
    );
    let sent: Vec<(u16, Vec<u8>)> = out.iter().map(|(i, b)| (i, b.to_vec())).collect();
    assert_eq!(sent.len(), 4, "a header, the two blobs and the end marker");
    assert_eq!(sent[0].0, 0x3087);
    assert_eq!(
        sent[0].1,
        vec![0, 0, 0, 0, 0, 0, 0x12, 0x34],
        "success, then the profile id"
    );
    assert_eq!(sent[1], (0x3088, vec![1, 2, 3]));
    assert_eq!(sent[2], (0x3088, vec![4, 5]));
    // The run ends with an empty 0x3089, as the client's own upload does.
    assert_eq!(sent[3], (0x3089, vec![]));
}

#[test]
fn the_profile_list_matches_the_captured_bytes() {
    // Built from the provisioned values, not from the captured bytes: profile 1,
    // named TestPlayer, 1234 points, rating 7.
    let mut p = Profile::new(ProfileId(1), UserId(1), Name::new("TestPlayer"));
    p.points = 1234;
    p.rating = 7;

    let Some(want) = captured("3010") else { return };
    assert_eq!(want.len(), 1);
    assert_eq!(want[0].0, 0x3012);
    assert_eq!(profile_list_body(&[p]), want[0].1);
}

#[test]
fn authentication_is_answered_with_a_bare_status() {
    // Not bundled with the profile list. This is the row that was wrong until
    // the recorded session was probed.
    let Some(want) = captured("3003") else { return };
    assert_eq!(
        want.len(),
        1,
        "the recorded session sends one packet, not two"
    );
    assert_eq!(want[0].0, ids::LOGIN_AUTH_REPLY);
    assert_eq!(want[0].1, vec![0, 0, 0, 0]);
}

#[test]
fn the_captured_hello_is_sixteen_bytes_not_four() {
    let Some(want) = captured("3001") else { return };
    assert_eq!(want[0].0, 0x3002);
    assert_eq!(want[0].1.len(), login::HELLO_REPLY_LEN);
    assert_eq!(want[0].1.len(), 16);
}

#[test]
fn the_captured_3050_reply_is_seventy_one_bytes() {
    let Some(want) = captured("3050") else { return };
    assert_eq!(want[0].1.len(), login::UNKNOWN_3050_REPLY_LEN);
    assert_eq!(want[0].1.len(), 0x47);
}

#[test]
fn the_captured_3060_reply_is_one_byte() {
    let Some(want) = captured("3060") else { return };
    assert_eq!(want[0].1.len(), login::UNKNOWN_3060_REPLY_LEN);
    assert_eq!(want[0].1, vec![0]);
}

#[test]
fn settings_are_reported_unavailable_when_storage_is_off() {
    let Some(want) = captured("308a") else { return };
    assert_eq!(want[0].0, 0x3087);
    assert_eq!(
        want[0].1,
        login::SETTINGS_UNAVAILABLE.to_be_bytes().to_vec()
    );
}

#[test]
fn the_default_handler_answers_the_ids_no_handler_claims() {
    // 0x3080 is registered on the main service, not this one, and 0x308c is not
    // registered anywhere. Both fall through to the default handler, and both
    // were captured doing exactly that.
    for (name, expected_id) in [("3080", 0x3081u16), ("308c", 0x308d)] {
        let Some(want) = captured(name) else { return };
        assert_eq!(want.len(), 1);
        assert_eq!(want[0].0, expected_id, "{name}");
        assert_eq!(want[0].1, vec![0, 0, 0, 0]);

        let reply = Pes6Profile::new()
            .unhandled_reply(&RequestKey::Id(want[0].0 - 1))
            .expect("answerable");
        assert_eq!(
            reply.packets,
            vec![(expected_id, vec![0, 0, 0, 0])],
            "{name}"
        );
    }
}

// --- Profile creation and deletion -----------------------------------------
//
// Probed live against the recorded session:
//
//     create slot 1 "BrandNew"    -> 0x3022  00 00 00 00
//     create slot 2 "TestPlayer"  -> 0x3022  ff ff fe fc   (name already held)
//     delete slot 1               -> 0x3032  00 00 00 00
//
// and the profile list before and after showed three fixed slots, with empty
// ones carrying id 0 and a blank name.

use pes_era_fixedbinary::{parse_create_profile, PROFILE_NAME_TAKEN};
use pes_world::command::{Message, Operation, Reject};
use pes_world::ConnId as Conn;

fn render(message: &Message) -> Vec<(u16, Vec<u8>)> {
    let mut out = PacketBuf::new();
    Pes6Profile::new().render(message, &mut out);
    out.iter().map(|(i, b)| (i, b.to_vec())).collect()
}

#[test]
fn a_creation_request_carries_a_slot_then_a_name() {
    let mut body = vec![1u8];
    body.extend_from_slice(b"BrandNew");
    body.resize(17, 0);
    assert_eq!(
        parse_create_profile(&body),
        Some((1, "BrandNew".to_string()))
    );
}

#[test]
fn a_creation_request_without_a_terminator_still_parses() {
    // The recorded session reads everything after the slot byte up to the
    // first NUL, so a name filling the field exactly is valid rather than
    // malformed.
    let mut body = vec![2u8];
    body.extend_from_slice(b"SixteenCharsXXXX");
    assert_eq!(
        parse_create_profile(&body),
        Some((2, "SixteenCharsXXXX".to_string()))
    );
}

#[test]
fn a_creation_request_with_no_name_parses_as_empty() {
    // Parsing succeeds and the World refuses it, so the failure is a refusal on
    // the right packet rather than a dropped request.
    assert_eq!(parse_create_profile(&[0u8]), Some((0, String::new())));
}

#[test]
fn an_empty_creation_request_is_malformed() {
    assert_eq!(parse_create_profile(&[]), None);
}

#[test]
fn creation_and_deletion_are_answered_with_a_bare_status() {
    let mut p = Profile::new(ProfileId(13), UserId(1), Name::new("BrandNew"));
    p.slot = 1;
    assert_eq!(
        render(&Message::ProfileCreated {
            profile: p,
            slot: 1
        }),
        vec![(0x3022u16, vec![0, 0, 0, 0])],
    );
    assert_eq!(
        render(&Message::ProfileDeleted {
            profile: ProfileId(13),
            slot: 1
        }),
        vec![(0x3032u16, vec![0, 0, 0, 0])],
    );
}

#[test]
fn a_taken_name_renders_the_observed_error_code() {
    // ff ff fe fc, from the live probe. No source comment names it; the only
    // reason to believe it is that the recorded session sent it.
    let packets = render(&Message::Rejected {
        operation: Operation::CreateProfile,
        reason: Reject::ProfileNameTaken,
    });
    assert_eq!(packets.len(), 1);
    assert_eq!(packets[0].0, 0x3022, "the refusal rides the creation reply");
    assert_eq!(packets[0].1, PROFILE_NAME_TAKEN.to_be_bytes().to_vec());
    assert_eq!(packets[0].1, vec![0xff, 0xff, 0xfe, 0xfc]);
}

#[test]
fn other_creation_refusals_do_not_use_the_name_taken_code() {
    // A distinct code exists for a name collision because the client tells the
    // player something specific about it. Reusing it for an unrelated failure
    // would put the wrong message on screen.
    for reason in [
        Reject::NoSuchSlot,
        Reject::SlotOccupied,
        Reject::NotAuthenticated,
    ] {
        let packets = render(&Message::Rejected {
            operation: Operation::CreateProfile,
            reason,
        });
        assert_ne!(packets[0].1, vec![0xff, 0xff, 0xfe, 0xfc], "{reason:?}");
    }
}

#[test]
fn the_requests_parse_into_the_right_commands() {
    use pes_runtime::Parsed;
    use pes_world::Command;

    let p = Pes6Profile::new();
    let mut body = vec![1u8];
    body.extend_from_slice(b"NewGuy\0");
    match p.parse(
        Conn(1),
        &Packet {
            id: ids::PROFILE_CREATE,
            count: 1,
            body,
        },
    ) {
        Parsed::Command(Command::CreateProfile { slot, name, .. }) => {
            assert_eq!(slot, 1);
            assert_eq!(name, "NewGuy");
        }
        other => panic!("unexpected: {other:?}"),
    }

    match p.parse(
        Conn(1),
        &Packet {
            id: ids::PROFILE_DELETE,
            count: 1,
            body: vec![2],
        },
    ) {
        Parsed::Command(Command::DeleteProfile { slot, .. }) => assert_eq!(slot, 2),
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn the_captured_creation_replies_match_what_we_render() {
    // corpus/login/captured-fb-pes6-profiles.json, probed live. Our side is built
    // from the domain outcome rather than from these bytes.
    let ok: Vec<u8> = vec![0, 0, 0, 0];
    let taken: Vec<u8> = vec![0xff, 0xff, 0xfe, 0xfc];

    let mut p = Profile::new(ProfileId(13), UserId(1), Name::new("BrandNew"));
    p.slot = 1;
    assert_eq!(
        render(&Message::ProfileCreated {
            profile: p,
            slot: 1
        })[0]
            .1,
        ok
    );
    assert_eq!(
        render(&Message::ProfileDeleted {
            profile: ProfileId(13),
            slot: 1
        })[0]
            .1,
        ok,
    );
    assert_eq!(
        render(&Message::Rejected {
            operation: Operation::CreateProfile,
            reason: Reject::ProfileNameTaken,
        })[0]
            .1,
        taken,
    );
}

// --- 0x3003 (LOGIN_AUTH), checked against an identity gate -----------------
//
// `handle_directly` writes the wire reply and stashes the decision;
// `side_effect` turns it into `Command::Authenticated` a moment later on the
// same turn. See `Pes6Profile::resolve_login`.

fn login_packet(token: &[u8; 16]) -> Packet {
    let mut body = vec![0u8; 48];
    body[32..48].copy_from_slice(token);
    Packet {
        id: ids::LOGIN_AUTH,
        count: 1,
        body,
    }
}

fn login_gate(mode: pes_identity::AuthMode) -> pes_identity::LoginGate {
    struct Memory(pes_identity::provider::MemoryIdentity, u32);
    impl pes_identity::LoginBackend for Memory {
        fn login(
            &mut self,
            credential: &pes_identity::Credential,
            mode: pes_identity::AuthMode,
            default_name: &str,
        ) -> Result<pes_identity::Resolution, pes_identity::IdentityError> {
            use pes_identity::provider::IdentityProvider;
            match self.0.resolve(credential)? {
                pes_identity::Resolution::Unknown if mode == pes_identity::AuthMode::Open => {
                    let account = pes_identity::provider::Account {
                        id: UserId(self.1),
                        display_name: Name::new(default_name),
                        external_id: None,
                        status: pes_identity::AccountStatus::Active,
                        relay: pes_world::model::RelayPolicy::Direct,
                    };
                    self.1 += 1;
                    self.0.insert(credential.clone(), account.clone());
                    Ok(pes_identity::Resolution::Ok(account))
                }
                other => Ok(other),
            }
        }
    }
    pes_identity::LoginGate::new(
        std::sync::Arc::new(std::sync::Mutex::new(Memory(Default::default(), 1))),
        mode,
    )
}

#[test]
fn with_no_gate_every_token_authenticates() {
    let profile = Pes6Profile::new();
    let packet = login_packet(&[7; 16]);
    let mut out = PacketBuf::new();
    assert!(profile.handle_directly(&packet, &mut out));
    let sent: Vec<(u16, Vec<u8>)> = out.iter().map(|(i, b)| (i, b.to_vec())).collect();
    assert_eq!(sent, vec![(ids::LOGIN_AUTH_REPLY, login::OK.to_vec())]);

    match profile.side_effect(pes_world::ConnId(1), &packet) {
        Some(pes_world::Command::Authenticated {
            account, profiles, ..
        }) => {
            assert!(profiles.is_empty());
            assert!(account.id.get() != 0, "an id was derived from the token");
        }
        other => panic!("expected authentication, got {other:?}"),
    }
}

#[test]
fn registered_mode_refuses_an_unlinked_token_and_authenticates_nobody() {
    let profile =
        Pes6Profile::new().with_login_gate(login_gate(pes_identity::AuthMode::Registered));
    let packet = login_packet(&[9; 16]);
    let mut out = PacketBuf::new();
    assert!(profile.handle_directly(&packet, &mut out));
    let sent: Vec<(u16, Vec<u8>)> = out.iter().map(|(i, b)| (i, b.to_vec())).collect();
    assert_eq!(
        sent,
        vec![(ids::LOGIN_AUTH_REPLY, login::LOGIN_REFUSED.to_vec())]
    );
    assert!(profile.side_effect(pes_world::ConnId(1), &packet).is_none());
}

#[test]
fn open_mode_still_authenticates_an_unrecognised_token_with_a_gate_wired() {
    let profile = Pes6Profile::new().with_login_gate(login_gate(pes_identity::AuthMode::Open));
    let packet = login_packet(&[3; 16]);
    let mut out = PacketBuf::new();
    assert!(profile.handle_directly(&packet, &mut out));
    let sent: Vec<(u16, Vec<u8>)> = out.iter().map(|(i, b)| (i, b.to_vec())).collect();
    assert_eq!(sent, vec![(ids::LOGIN_AUTH_REPLY, login::OK.to_vec())]);
    assert!(matches!(
        profile.side_effect(pes_world::ConnId(1), &packet),
        Some(pes_world::Command::Authenticated { .. })
    ));
}

#[test]
fn the_same_token_resolves_to_the_same_account_twice() {
    // Whether from the gate's own account table or, with none configured,
    // from the token's own hash: a reconnect must not become a new player.
    let profile = Pes6Profile::new();
    let packet = login_packet(&[42; 16]);
    let mut out = PacketBuf::new();
    profile.handle_directly(&packet, &mut out);
    let Some(pes_world::Command::Authenticated { account: first, .. }) =
        profile.side_effect(pes_world::ConnId(1), &packet)
    else {
        panic!("expected authentication");
    };

    let mut out = PacketBuf::new();
    profile.handle_directly(&packet, &mut out);
    let Some(pes_world::Command::Authenticated {
        account: second, ..
    }) = profile.side_effect(pes_world::ConnId(2), &packet)
    else {
        panic!("expected authentication");
    };
    assert_eq!(first.id, second.id);
}

#[test]
fn a_profile_is_listed_in_its_own_slot() {
    let mut p = Profile::new(ProfileId(5), UserId(1), Name::new("second"));
    p.slot = 1;
    let body = pes_era_fixedbinary::profile_list_body(&[p]);
    let record = |slot: usize| {
        &body[4 + slot * pes_era_fixedbinary::PROFILE_RECORD_LEN..]
            [..pes_era_fixedbinary::PROFILE_RECORD_LEN]
    };
    assert_eq!(&record(0)[1..5], &[0, 0, 0, 0], "slot 0 is empty");
    assert_eq!(&record(1)[1..5], &[0, 0, 0, 5], "the profile is in slot 1");
}

mod access_rules {
    use pes_era_fixedbinary::access::AccessPolicy;
    use pes_era_fixedbinary::{ids, Pes6Profile};
    use pes_proto::Packet;
    use pes_runtime::{PacketBuf, TitleProfile};
    use pes_world::{Command, ConnId};
    use std::sync::Arc;

    /// A login payload with `roster` at PES6's roster offset, encrypted as a
    /// client sends it.
    fn login(roster: [u8; 16]) -> Packet {
        let mut plain = vec![0u8; 80];
        plain[32..48].copy_from_slice(&[9; 16]);
        plain[58..74].copy_from_slice(&roster);
        pes_proto::crypt::LoginCipher::pes6()
            .unwrap()
            .encrypt(&mut plain)
            .unwrap();
        Packet {
            id: ids::LOGIN_AUTH,
            count: 1,
            body: plain,
        }
    }

    fn answer(profile: &Pes6Profile, packet: &Packet) -> (Vec<u8>, Option<Command>) {
        let mut out = PacketBuf::new();
        assert!(profile.handle_directly(packet, &mut out));
        let reply = out
            .iter()
            .next()
            .map(|(_, b)| b.to_vec())
            .expect("an answer");
        (reply, profile.side_effect(ConnId(1), packet))
    }

    #[test]
    fn a_second_login_of_an_account_online_is_refused_when_asked() {
        let policy = Arc::new(AccessPolicy::new(vec![], 0, true, false));
        let packet = login([7; 16]);
        let (code, command) = answer(&Pes6Profile::new().with_access(policy.clone()), &packet);
        assert_eq!(code, vec![0; 4]);
        let Some(Command::AuthenticatedWithRoster {
            account, roster, ..
        }) = command
        else {
            panic!("{command:?}")
        };
        assert_eq!(roster, [7; 16]);
        policy.publish_online([account.id].into_iter().collect());
        let (code, command) = answer(&Pes6Profile::new().with_access(policy), &packet);
        assert_eq!(code, vec![0xff, 0xff, 0xff, 0x11]);
        assert!(command.is_none());
    }

    #[test]
    fn at_the_user_cap_a_new_player_is_refused_and_one_already_online_is_not() {
        let policy = Arc::new(AccessPolicy::new(vec![], 1, false, false));
        let packet = login([7; 16]);
        let (code, command) = answer(&Pes6Profile::new().with_access(policy.clone()), &packet);
        assert_eq!(code, vec![0; 4], "under the cap");
        let Some(Command::AuthenticatedWithRoster { account, .. }) = command else {
            panic!("{command:?}")
        };
        // Somebody else fills the one place.
        policy.publish_online(
            [pes_world::ids::UserId(account.id.get() + 1)]
                .into_iter()
                .collect(),
        );
        let (code, command) = answer(&Pes6Profile::new().with_access(policy.clone()), &packet);
        assert_eq!(
            code,
            vec![0xff, 0xff, 0xff, 0x10],
            "a new player at the cap is refused"
        );
        assert!(command.is_none());
        // The same account online already, moving between services, is let in.
        policy.publish_online([account.id].into_iter().collect());
        let (code, _) = answer(&Pes6Profile::new().with_access(policy.clone()), &packet);
        assert_eq!(code, vec![0; 4]);
        // The cap changed at run time takes effect at once.
        policy.publish_online(
            [pes_world::ids::UserId(account.id.get() + 1)]
                .into_iter()
                .collect(),
        );
        policy.set_max_users(0);
        let (code, _) = answer(&Pes6Profile::new().with_access(policy.clone()), &packet);
        assert_eq!(code, vec![0; 4], "zero is no cap");
        policy.set_max_users(5000);
        assert_eq!(policy.max_users(), 1000, "clamped");
    }

    #[test]
    fn a_login_without_a_roster_hash_is_refused_when_one_is_required() {
        let policy = Arc::new(AccessPolicy::new(vec![], 0, false, true));
        let (code, _) = answer(&Pes6Profile::new().with_access(policy), &login([0; 16]));
        assert_eq!(code, vec![0xff, 0xff, 0xff, 0x12]);
    }
}

#[test]
fn the_3052_reply_is_the_client_s_75_bytes_with_a_date_at_26() {
    let got = direct(0x3050);
    assert_eq!(got.len(), 1);
    let (id, body) = &got[0];
    assert_eq!((*id, body.len()), (0x3052, 75));
    let date = std::str::from_utf8(&body[26..45]).expect("text");
    assert_eq!(
        (&date[4..5], &date[10..11], &date[13..14]),
        ("-", " ", ":"),
        "{date}"
    );
}
