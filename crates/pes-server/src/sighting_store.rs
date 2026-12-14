//! Keeps the shared ports' title sightings in the server's database, so a
//! restart does not make a connected client forget which game it plays.
//!
//! A PES 2010 to PES 2013 connection to a service port carries nothing that
//! names its title (READ from the first frames: `MSG_REQCCODE` and
//! `MSG_REQAUTH` have no build or title field, and the user agent is
//! `WinningEleven/12.0` for PES 2010 to PES 2012). The only evidence is the
//! sighting its gate connection left for the address, and a client past its
//! gate step does not go through the gate again after the server restarts.

use pes_proto::Title;
use pes_service_gate::gate_detect::{SightingStore, StoredSighting};
use pes_storage_sqlite::{SightingRow, SqliteSightings};

pub struct DbSightings(pub SqliteSightings);

impl SightingStore for DbSightings {
    fn save(&mut self, row: &StoredSighting) {
        let row = SightingRow {
            address: row.address.to_string(),
            title: row.title.as_str().to_string(),
            http_at: row.http_at,
            gate_at: row.gate_at,
        };
        if let Err(e) = self.0.save(&row) {
            tracing::warn!(%e, "a title sighting was not stored");
        }
    }

    fn load_since(&mut self, since: i64) -> Vec<StoredSighting> {
        match self.0.load_since(since) {
            Ok(rows) => rows
                .into_iter()
                .filter_map(|r| {
                    Some(StoredSighting {
                        address: r.address.parse().ok()?,
                        title: Title::from_str(&r.title)?,
                        http_at: r.http_at,
                        gate_at: r.gate_at,
                    })
                })
                .collect(),
            Err(e) => {
                tracing::warn!(%e, "stored title sightings were not read");
                Vec::new()
            }
        }
    }
}

/// The sightings of this run: kept in `database` when it names one, in memory
/// otherwise or when it will not open.
pub fn open(
    database: &str,
    keep: std::time::Duration,
) -> std::sync::Arc<pes_service_gate::gate_detect::Sightings> {
    let database = database.trim();
    if database.is_empty() {
        return Default::default();
    }
    match SqliteSightings::open(database) {
        Ok(db) => {
            let sightings =
                pes_service_gate::gate_detect::Sightings::persistent(DbSightings(db), keep);
            tracing::info!(
                addresses = sightings.addresses(),
                "title sightings restored"
            );
            sightings
        }
        Err(e) => {
            tracing::error!(%e, %database, "cannot open the sightings table; they are kept in memory for this run");
            Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_era_keyvalue::envelope::{self, ENVELOPE_ID};
    use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
    use pes_era_keyvalue::Context;
    use pes_proto::{codec, Framing, KvMessage, LoginCipher, Packet};
    use pes_runtime::{Parsed, TitleProfile};
    use pes_service_gate::gate_detect::{DetectConfig, Group};
    use pes_service_gate::service_detect::{read_first_frame, FramePeek, SharedService};
    use pes_world::ids::{LobbyId, ProfileId, UserId};
    use pes_world::model::{Account, Name, Profile, RelayPolicy};
    use pes_world::{Command, ConnId, LobbyConfig, World};
    use std::net::IpAddr;
    use std::time::{Duration, Instant};

    const TEXT_TITLES: [Title; 5] = [
        Title::Pes2010,
        Title::Pes2011,
        Title::Pes2012,
        Title::Pes2013,
        Title::Pes2014,
    ];

    fn service(database: &str) -> SharedService {
        let config = DetectConfig::default();
        SharedService {
            group: Group {
                titles: TEXT_TITLES.to_vec(),
                default: Title::Pes2013,
            },
            sightings: open(database, config.session),
            config,
        }
    }

    /// The first frame of a PES 2010 to PES 2013 service connection: the
    /// 0x0060 envelope with a text body.
    fn first_frame() -> pes_service_gate::service_detect::FirstFrame {
        let mut m = KvMessage::new();
        m.set_text("msg", "MSG_REQCCODE");
        m.set_num("rqid", 1);
        let mut body = m.to_inner_body(0);
        LoginCipher::pes2013_shared().encrypt(&mut body).unwrap();
        let bytes = codec::encode_with(&Framing::PES2013, 0x0060, 1, &body);
        match read_first_frame(&bytes) {
            FramePeek::Frame(f) => f,
            other => panic!("{other:?}"),
        }
    }

    fn quick_match_start(rqid: i64) -> Packet {
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, rqid);
        m.set_text(envelope::MSG, "MSG_QUICK_REQ_MATCHING_START");
        m.set_text(envelope::SVRTYPE, Context::Menu.svrtype());
        let cipher = LoginCipher::pes2013().unwrap();
        Packet::new(
            ENVELOPE_ID,
            rqid as u32,
            envelope::encode_body(&cipher, &m).unwrap(),
        )
    }

    fn seat(w: &mut World, n: u32, title: Title) -> ConnId {
        let conn = ConnId(n as u64);
        w.apply(Command::Connected { conn, title });
        w.apply(Command::Authenticated {
            conn,
            account: Account {
                id: UserId(n),
                display_name: Name::new(format!("user{n}")),
                external_id: None,
                relay: RelayPolicy::Direct,
            },
            profiles: vec![Profile::new(
                ProfileId(n as i32),
                UserId(n),
                Name::new(format!("p{n}")),
            )],
        });
        w.apply(Command::SelectProfile {
            conn,
            profile: ProfileId(n as i32),
        });
        w.apply(Command::JoinLobby {
            conn,
            lobby: LobbyId(1),
        });
        conn
    }

    /// Two clients of `title` log in through the gate, the server restarts
    /// (a new `Sightings` over the same database file and a new World), and
    /// both reconnect to a service port with no gate step: they are served as
    /// `title`, and their Quick Match starts queue and pair.
    fn restart_keeps(title: Title) {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("revo.db");
        let db = db.to_str().unwrap();
        let frame = first_frame();
        let (a, b): (IpAddr, IpAddr) =
            ("192.0.2.31".parse().unwrap(), "192.0.2.32".parse().unwrap());

        let first = service(db);
        for address in [a, b] {
            let _gate = first.sightings.track(address, title);
        }
        first.sightings.flush();
        drop(first);

        let second = service(db);
        // Later than the closed-connection grace, as a slow reconnect is.
        let at = Instant::now() + Duration::from_secs(600);
        for address in [a, b] {
            let v = second.decide(address, Some(&frame), at);
            assert_eq!(v.title, title, "{v:?}");
        }

        let mut world = World::new([LobbyConfig {
            id: LobbyId(1),
            name: "Open".into(),
            capacity: 100,
            max_rooms: 8,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title,
        }]);
        let profile = LobbyProfile::menu_and_rooms(title, MenuHandler::default());
        let mut paired = false;
        for n in [1, 2] {
            let conn = seat(&mut world, n, title);
            let Parsed::Command(command) = profile.parse(conn, &quick_match_start(7)) else {
                panic!("the start is not routed to the World for {title:?}");
            };
            assert!(matches!(command, Command::QuickMatch { .. }), "{command:?}");
            let out = world.apply(command);
            paired |= format!("{:?}", out.effects).contains("QuickMatchPaired");
        }
        assert!(paired, "{title:?}: two Quick Match starts paired");
    }

    #[test]
    fn pes2011_is_still_identified_and_pairs_after_a_restart() {
        restart_keeps(Title::Pes2011);
    }

    #[test]
    fn pes2012_is_still_identified_and_pairs_after_a_restart() {
        restart_keeps(Title::Pes2012);
    }

    #[test]
    fn pes2010_and_pes2013_are_still_identified_after_a_restart() {
        for title in [Title::Pes2010, Title::Pes2013] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("revo.db");
            let db = db.to_str().unwrap();
            let a: IpAddr = "192.0.2.40".parse().unwrap();
            let first = service(db);
            drop(first.sightings.track(a, title));
            first.sightings.flush();
            drop(first);
            let v = service(db).decide(a, Some(&first_frame()), Instant::now());
            assert_eq!(v.title, title);
        }
    }

    #[test]
    fn a_database_that_will_not_open_keeps_sightings_in_memory() {
        let s = open("/nonexistent-dir/x/revo.db", Duration::from_secs(60));
        assert_eq!(s.addresses(), 0);
    }
}
