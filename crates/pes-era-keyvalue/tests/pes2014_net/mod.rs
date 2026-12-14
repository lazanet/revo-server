//! A PES 2014 session through the chain a PES 2014 listener serves and a real
//! World, along the path the runtime takes: a request encoded as the client
//! encodes it (deflated JSON behind the inner header), parked, answered
//! directly or routed to the World, its effects rendered for each recipient
//! and decoded back from the wire.
//!
//! Every message that comes back is held against the field list the client's
//! own decoder reads for that command (`corpus/pes2014/reference/command-schema.txt`,
//! READ), and every request this harness sends against the fields the client's
//! encoder writes. A reply with a field the decoder does not read, or a request
//! with one the encoder never writes, fails here instead of passing unseen.

#![allow(dead_code)]

use std::collections::{BTreeSet, HashMap};

use pes_era_keyvalue::account::AccountStore;
use pes_era_keyvalue::envelope::{self, BodyFormat};
use pes_era_keyvalue::pes2021::{profile, Pes2021Config, Pes2021Profile};
use pes_era_keyvalue::schema;
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::parked::Parked;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::Effect;
use pes_world::ids::LobbyId;
use pes_world::{ConnId, LobbyConfig, World};

pub const TITLE: Title = Title::Pes2014;

pub struct Net {
    pub world: World,
    pub accounts: AccountStore,
    konami: Option<pes_era_keyvalue::konami_login::KonamiLogins>,
    settings: pes_era_keyvalue::player_settings::PlayerSettings,
    links: HashMap<ConnId, Pes2021Profile>,
    render: Pes2021Profile,
    parked: HashMap<ConnId, Parked>,
    inbox: HashMap<ConnId, Vec<KvMessage>>,
    /// Every message a client received, in order, for the reply audit.
    pub seen: Vec<KvMessage>,
}

fn cipher() -> LoginCipher {
    LoginCipher::pes2013().unwrap()
}

const ENVELOPE: &[&str] = &["msg", "msgid", "rqid", "result", "svrtype", "client"];

/// Names the decoder reads for `command` and the encoder writes for it, from
/// the 2014 schema, or `None` for a name the schema does not list.
fn fields(command: &str) -> Option<(BTreeSet<String>, BTreeSet<String>)> {
    let c = schema::for_title(TITLE)?.get(command)?;
    Some((
        c.sends.iter().cloned().collect(),
        c.reads.iter().map(|(n, _)| n.clone()).collect(),
    ))
}

/// Keys of a message and of every record and list entry inside it.
fn all_keys(m: &KvMessage, out: &mut BTreeSet<String>) {
    for (k, v) in m.iter() {
        out.insert(k.to_string());
        collect(v, out);
    }
}

fn collect(v: &pes_proto::kv::KvValue, out: &mut BTreeSet<String>) {
    use pes_proto::kv::KvValue;
    match v {
        KvValue::Record(r) => all_keys(r, out),
        KvValue::List(l) => l.iter().for_each(|e| all_keys(e, out)),
        KvValue::Array(a) => a.iter().for_each(|e| collect(e, out)),
        _ => {}
    }
}

/// Fail on a field the client's decoder for this message does not read.
pub fn audit_reply(m: &KvMessage) {
    let Some(command) = m.command() else { return };
    if schema::pes2014_name_only(command) {
        return;
    }
    let (_, reads) = fields(command)
        .unwrap_or_else(|| panic!("{command} is a message PES 2014's schema does not list"));
    let mut keys = BTreeSet::new();
    all_keys(m, &mut keys);
    let extra: Vec<&String> = keys
        .iter()
        .filter(|k| !ENVELOPE.contains(&k.as_str()) && !reads.contains(*k))
        .collect();
    assert!(
        extra.is_empty(),
        "{command} carries {extra:?}, which PES 2014's decoder does not read: {m:?}"
    );
}

/// Fail on a request field the client's encoder for this command never writes.
pub fn audit_request(m: &KvMessage) {
    let Some(command) = m.command() else { return };
    if schema::pes2014_name_only(command) {
        return;
    }
    let (sends, _) = fields(command)
        .unwrap_or_else(|| panic!("{command} is a request PES 2014's schema does not list"));
    let mut keys = BTreeSet::new();
    all_keys(m, &mut keys);
    let extra: Vec<&String> = keys
        .iter()
        .filter(|k| !ENVELOPE.contains(&k.as_str()) && !sends.contains(*k))
        .collect();
    assert!(
        extra.is_empty(),
        "{command} request carries {extra:?}, which PES 2014's encoder never writes: {m:?}"
    );
}

impl Net {
    pub fn new() -> Self {
        Self::with_konami(None)
    }

    /// A net whose connections tie PES 2014 logins to these Konami ID posts,
    /// built the way the server builds its config (`Pes2021Config::konami`).
    pub fn with_konami(konami: Option<pes_era_keyvalue::konami_login::KonamiLogins>) -> Self {
        let world = World::new((1..=2).map(|i| LobbyConfig {
            id: LobbyId(i),
            name: format!("Lobby {i}"),
            capacity: 100,
            max_rooms: 8,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title: TITLE,
        }));
        let accounts = AccountStore::default();
        let settings = pes_era_keyvalue::player_settings::PlayerSettings::default();
        let render = profile(
            TITLE,
            &Pes2021Config {
                accounts: accounts.clone(),
                settings: settings.clone(),
                konami: konami.clone(),
                ..Default::default()
            },
        );
        Self {
            konami,
            world,
            accounts,
            settings,
            links: HashMap::new(),
            render,
            parked: HashMap::new(),
            inbox: HashMap::new(),
            seen: Vec::new(),
        }
    }

    /// A retail PC client's login: empty `username`, only `hash`. Nothing is
    /// created for it beforehand.
    pub fn login_pc(&mut self, conn: ConnId, hash: &str) {
        let config = Pes2021Config {
            accounts: self.accounts.clone(),
            settings: self.settings.clone(),
            konami: self.konami.clone(),
            ..Default::default()
        };
        self.links.insert(conn, profile(TITLE, &config));
        self.world
            .apply(pes_world::Command::Connected { conn, title: TITLE });
        let mut challenge = request("CMD_GET_CHALLENGECODE", 1);
        challenge.set_text("platform", "PC");
        self.send_unaudited(conn, challenge);
        let mut login = request("CMD_LOGIN", 2);
        login
            .set_text("username", "")
            .set_text("hash", hash)
            .set_text("platform", "PC");
        self.send_unaudited(conn, login);
        let got = self.take(conn);
        assert_eq!(one(&got, "CMD_LOGIN").text("result"), Some("NOERR"));
    }

    /// The players' stored records, shared by every connection of this net.
    pub fn settings(&self) -> pes_era_keyvalue::player_settings::PlayerSettings {
        self.settings.clone()
    }

    /// A client that has logged in and picked its player. Its `pid` is the
    /// title's id for the platform id it logged in under.
    pub fn connect(&mut self, conn: ConnId, pid: i64, name: &str) {
        self.connect_with_replies(conn, pid, name);
    }

    /// [`Net::connect`], returning the login's reply and the session's.
    pub fn connect_with_replies(
        &mut self,
        conn: ConnId,
        pid: i64,
        name: &str,
    ) -> (KvMessage, KvMessage) {
        let platform = platform_for(pid);
        self.accounts.create_for(&platform.to_string(), name);
        let config = Pes2021Config {
            accounts: self.accounts.clone(),
            settings: self.settings.clone(),
            konami: self.konami.clone(),
            ..Default::default()
        };
        self.links.insert(conn, profile(TITLE, &config));
        self.world
            .apply(pes_world::Command::Connected { conn, title: TITLE });
        let mut login = request("CMD_LOGIN", 1);
        login
            .set_text("username", &format!("{platform:x}"))
            .set_text("hash", "")
            .set_text("platform", "STEAM");
        self.send(conn, login);
        let got = self.take(conn);
        let login = one(&got, "CMD_LOGIN").clone();
        let mut select = request("CMD_SET_CURRENTPLAYER", 2);
        select
            .set_text("lang", "EN")
            .set_text("region", "REGION_NA");
        self.send(conn, select);
        let got = self.take(conn);
        let session = one(&got, "CMD_SET_CURRENTPLAYER").clone();
        self.inbox.clear();
        (login, session)
    }

    pub fn send(&mut self, conn: ConnId, message: KvMessage) {
        audit_request(&message);
        self.send_unaudited(conn, message);
    }

    pub fn send_unaudited(&mut self, conn: ConnId, message: KvMessage) {
        let frames = envelope::encode_frames_for(BodyFormat::of(TITLE), &cipher(), &message);
        assert_eq!(frames.len(), 1);
        let packet = Packet {
            id: frames[0].0,
            count: 0,
            body: frames[0].1.clone(),
        };
        let link = &self.links[&conn];
        if let Some(park) = link.park(&packet) {
            self.parked
                .entry(conn)
                .or_default()
                .park(&park.command, park.correlation);
        }
        let mut direct = PacketBuf::new();
        let mut commands = Vec::new();
        let mut answered = Vec::new();
        if link.handle_directly(&packet, &mut direct) {
            answered = direct.iter().map(|(_, body)| decode(body)).collect();
        } else if let Parsed::Command(command) = link.parse(conn, &packet) {
            commands.push(command);
        }
        commands.extend(link.side_effect(conn, &packet));
        self.deliver(conn, answered);
        for command in commands {
            self.apply(command);
        }
    }

    /// Apply a World command and deliver what it sends, rendered for each
    /// recipient as the runtime does.
    pub fn apply(&mut self, command: pes_world::Command) {
        let outcome = self.world.apply(command);
        for effect in outcome.effects {
            let (conns, message) = match effect {
                Effect::Send { conn, message } => (vec![conn], message),
                Effect::Broadcast { conns, message } => (conns, message),
                Effect::Disconnect { .. } => continue,
            };
            for to in conns {
                self.push(to, &message);
            }
        }
    }

    /// Render one World message for `to` and deliver it, audited against the
    /// 2014 decoders like everything else.
    pub fn push(&mut self, to: ConnId, message: &pes_world::command::Message) {
        let parked = self.parked.entry(to).or_default().clone();
        let correlation = self.render.correlation(&parked, message);
        let mut out = PacketBuf::new();
        self.render.render_for(to, correlation, message, &mut out);
        let decoded: Vec<KvMessage> = out.iter().map(|(_, body)| decode(body)).collect();
        self.deliver(to, decoded);
    }

    fn deliver(&mut self, to: ConnId, messages: Vec<KvMessage>) {
        for m in &messages {
            audit_reply(m);
            self.seen.push(m.clone());
        }
        self.inbox.entry(to).or_default().extend(messages);
    }

    pub fn take(&mut self, conn: ConnId) -> Vec<KvMessage> {
        self.inbox.remove(&conn).unwrap_or_default()
    }
}

/// Decode a frame body the way the client does: the inner header, inflate,
/// JSON. The `msgid` becomes `msg` as the server's own decoder does.
pub fn decode(body: &[u8]) -> KvMessage {
    let m = envelope::decode_body_for(BodyFormat::of(TITLE), &cipher(), body)
        .expect("a frame this server wrote decodes");
    assert!(
        m.get(pes_era_keyvalue::service::ANSWERS).is_none(),
        "the request number's carrier reached the wire: {m:?}"
    );
    m
}

pub fn request(command: &str, rqid: i64) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command)
        .set_num(envelope::RQID, rqid)
        .set_text("svrtype", "MENU");
    m
}

pub fn named<'a>(messages: &'a [KvMessage], command: &str) -> Vec<&'a KvMessage> {
    messages
        .iter()
        .filter(|m| m.command() == Some(command))
        .collect()
}

pub fn one<'a>(messages: &'a [KvMessage], command: &str) -> &'a KvMessage {
    let found = named(messages, command);
    assert_eq!(found.len(), 1, "expected one {command}, got {messages:?}");
    found[0]
}

/// A platform id for which this title's player id is `pid`.
pub fn platform_for(pid: i64) -> u64 {
    let salt = pes_era_keyvalue::account::title_pid(TITLE, "0").unwrap() as u64;
    0x0110_0001_0000_0000 | (pid as u64 ^ salt)
}

/// Three players in lobby 1; ids chosen per test (`base`) so the process-wide
/// views of parallel tests never meet. Returns the net, the connections and
/// the three pids.
pub fn three(base: u64) -> (Net, [ConnId; 3], [i64; 3]) {
    let mut net = Net::new();
    let conns = [ConnId(base + 1), ConnId(base + 2), ConnId(base + 3)];
    let pids = [101 + base as i64, 102 + base as i64, 103 + base as i64];
    for (conn, (pid, name)) in conns.iter().zip(pids.iter().zip(["alice", "bob", "carol"])) {
        net.connect(*conn, *pid, name);
    }
    for (i, conn) in conns.iter().enumerate() {
        let mut join = request("CMD_JOIN_LOBBY", 10 + i as i64);
        join.set_num("lobby_id", 1);
        net.send(*conn, join);
        let got = net.take(*conn);
        let reply = one(&got, "CMD_JOIN_LOBBY");
        assert_eq!(reply.text("result"), Some("NOERR"));
        assert_eq!(reply.num("rqid"), Some(10 + i as i64));
    }
    (net, conns, pids)
}
