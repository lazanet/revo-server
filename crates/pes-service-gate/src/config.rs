//! What this service tells a client.
//!
//! All of it is deployment configuration rather than domain state, which is why
//! none of these handlers reach the World.

/// What a server-list entry points at.
///
/// The semantic role, separate from the numeric code on the wire, because the two
/// generations do not agree on the codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerRole {
    Login,
    Main,
    NetworkMenu,
    /// PES 2009's code 1, which has no PES6 counterpart. **Inferred** to be
    /// the gate itself, since it names the port the gate is taken to be on;
    /// no other title lists its gate.
    Gate,
}

/// Wire code and position for each role, per generation.
///
/// **The two generations disagree on both.** This was caught by probing a running
/// recorded session, not by reading: PES5 and PES6 answer 0x2005 (server list)
/// with different codes in a different order, and reading only PES5's gives the
/// wrong answer for PES6.
///
/// | Role | PES5 code | PES6 code | PES5 position | PES6 position |
/// |---|---|---|---|---|
/// | Main | 2 | 3 | first | second |
/// | Network menu | 3 | 8 | second | third |
/// | Login | 1 | 2 | third | first |
///
/// The client keys its internal service table on the code, so serving a PES5
/// client the PES6 codes would point it at the wrong services.
impl ServerRole {
    /// The numeric code this generation sends for this role.
    pub fn code(self, variant: pes_proto::Title) -> u16 {
        use pes_proto::Title::*;
        match (variant, self) {
            (_, ServerRole::Gate) => 1,
            // PES 2009 keeps PES6's three codes (observed in its replayed
            // server list, which adds a code 1 in front of them).
            (Pes6 | We2007 | Pes2008 | Pes2009, ServerRole::Login) => 2,
            (Pes6 | We2007 | Pes2008 | Pes2009, ServerRole::Main) => 3,
            (Pes6 | We2007 | Pes2008 | Pes2009, ServerRole::NetworkMenu) => 8,
            (_, ServerRole::Login) => 1,
            (_, ServerRole::Main) => 2,
            (_, ServerRole::NetworkMenu) => 3,
        }
    }

    /// The order this generation sends the three entries in.
    pub fn order(variant: pes_proto::Title) -> [ServerRole; 3] {
        use pes_proto::Title::*;
        match variant {
            Pes6 | We2007 | Pes2008 | Pes2009 => {
                [ServerRole::Login, ServerRole::Main, ServerRole::NetworkMenu]
            }
            _ => [ServerRole::Main, ServerRole::NetworkMenu, ServerRole::Login],
        }
    }
}

/// One entry in a `0x2003` server-list record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerEntry {
    /// Always `-1` in the recorded session. Kept as a field rather than baked in,
    /// because nothing establishes that it is a constant rather than an id that
    /// happens to be unused.
    pub id: i32,
    pub role: ServerRole,
    /// The numeric code on the wire, which differs by generation. Stored rather
    /// than derived so a deployment can override it without patching this crate.
    pub code: u16,
    /// Padded to [`NAME_LEN`] on the wire.
    pub name: String,
    /// Dotted-quad, padded to [`IP_LEN`]. This is the address a client on the
    /// far side of a NAT has to reach, so it is the deployment's public address
    /// rather than anything discovered from the socket.
    pub ip: String,
    pub port: u16,
    /// Reported occupancy. The recorded session sends `online - 1` on the main
    /// service entry and zero on the others.
    pub occupants: u16,
    /// The record's last field.
    ///
    /// A repeat of the code in every PES6 record a recorded session sends. PES
    /// 2009's replayed list carries 1, 200, 300, 803, 804 and 805 there, so it
    /// is a field of its own; what it means is not known.
    pub tail: u16,
}

impl ServerEntry {
    pub fn new(
        variant: pes_proto::Title,
        role: ServerRole,
        name: &str,
        ip: &str,
        port: u16,
    ) -> Self {
        Self {
            id: -1,
            role,
            code: role.code(variant),
            name: name.to_string(),
            ip: ip.to_string(),
            port,
            occupants: 0,
            tail: role.code(variant),
        }
    }

    pub fn with_occupants(mut self, n: u16) -> Self {
        self.occupants = n;
        self
    }
}

/// One message-of-the-day entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewsItem {
    /// Padded to [`NEWS_TITLE_LEN`].
    pub title: String,
    /// Truncated to [`NEWS_TEXT_MAX`]. Sent variable-length rather than padded;
    /// see [`crate::profile`] for why.
    pub text: String,
}

impl NewsItem {
    pub fn new(title: &str, text: &str) -> Self {
        Self {
            title: title.to_string(),
            text: text.to_string(),
        }
    }
}

/// Width of the name field in a server-list record.
pub const NAME_LEN: usize = 32;
/// Width of the address field in a server-list record.
///
/// Fifteen bytes, which is exactly `255.255.255.255` with no room for a
/// terminator. An address that does not fit cannot be sent, so the deployment has
/// to be reachable by dotted-quad.
pub const IP_LEN: usize = 15;
/// Bytes per server-list record.
pub const RECORD_LEN: usize = 4 + 4 + NAME_LEN + IP_LEN + 2 + 2 + 2;
/// Width of the title field in a news item.
pub const NEWS_TITLE_LEN: usize = 64;
/// Width of the timestamp field in a news item.
pub const NEWS_TIMESTAMP_LEN: usize = 19;
/// Longest news body the recorded session will send.
pub const NEWS_TEXT_MAX: usize = 512;

/// Everything this service serves.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewsConfig {
    pub servers: Vec<ServerEntry>,
    pub news: Vec<NewsItem>,
    /// Where this server's ranking and group pages are, as `http://host:port`
    /// with no trailing slash, for the `0x2200` list. `None` answers it with
    /// an empty list, which clients accept.
    pub ranking_base: Option<String>,
}

impl NewsConfig {
    pub fn new() -> Self {
        Self::default()
    }

    /// The three entries a client needs, pointing at one host.
    ///
    /// Codes and ordering follow the generation, per [`ServerRole`]. The names
    /// are the recorded session's: the main entry carries the server's own name
    /// and the other two are fixed strings.
    pub fn single_host(
        variant: pes_proto::Title,
        ip: &str,
        server_name: &str,
        main: u16,
        network_menu: u16,
        login: u16,
    ) -> Self {
        let servers = ServerRole::order(variant)
            .into_iter()
            .map(|role| match role {
                ServerRole::Login => ServerEntry::new(variant, role, "LOGIN", ip, login),
                ServerRole::Main => ServerEntry::new(variant, role, server_name, ip, main),
                ServerRole::NetworkMenu => {
                    ServerEntry::new(variant, role, "NETWORK_MENU", ip, network_menu)
                }
                ServerRole::Gate => unreachable!("no generation's order lists the gate"),
            })
            .collect();
        Self {
            servers,
            news: Vec::new(),
            ranking_base: None,
        }
    }

    /// PES 2009's six entries.
    ///
    /// Codes, order, tails and the two network-menu entries on the gate's
    /// port are PES 2009's replayed list exactly (observed); the ports are
    /// this deployment's for each role. The names are empty and the ids zero,
    /// as the replay's are. Every PES 2009 port this server binds answers every
    /// PES 2009 request, the gate's included, so an entry naming the gate's
    /// port for a network-menu code still reaches a service that answers it.
    pub fn pes2009(ip: &str, gate: u16, login: u16, main: u16, network_menu: u16) -> Self {
        Self::pes2009_shaped(
            pes_proto::Title::Pes2009,
            ip,
            gate,
            login,
            main,
            network_menu,
        )
    }

    /// PES 2008's list: PES 2009's six entries (CHOSEN). The client's
    /// `0x2003` parser (0xb03af0) reads PES6's record, up to 200 of them,
    /// which PES 2009's list is made of; which codes it looks for is not
    /// read, and PES 2009's carry PES6's three.
    pub fn pes2008(ip: &str, gate: u16, login: u16, main: u16, network_menu: u16) -> Self {
        Self::pes2009_shaped(
            pes_proto::Title::Pes2008,
            ip,
            gate,
            login,
            main,
            network_menu,
        )
    }

    fn pes2009_shaped(
        title: pes_proto::Title,
        ip: &str,
        gate: u16,
        login: u16,
        main: u16,
        network_menu: u16,
    ) -> Self {
        let entry = |role: ServerRole, port: u16, tail: u16| ServerEntry {
            id: 0,
            name: String::new(),
            tail,
            ..ServerEntry::new(title, role, "", ip, port)
        };
        let servers = vec![
            entry(ServerRole::Gate, gate, 1),
            entry(ServerRole::Login, login, 200),
            entry(
                ServerRole::Main,
                main,
                pes_era_fixedbinary::pes2009::MAIN_SERVER_TAIL,
            ),
            entry(ServerRole::NetworkMenu, gate, 803),
            entry(ServerRole::NetworkMenu, gate, 804),
            entry(ServerRole::NetworkMenu, network_menu, 805),
        ];
        Self {
            servers,
            news: Vec::new(),
            ranking_base: None,
        }
    }

    /// List ranking pages under `base` on `0x2200`.
    pub fn with_ranking_base(mut self, base: impl Into<String>) -> Self {
        self.ranking_base = Some(base.into());
        self
    }

    pub fn with_news(mut self, items: Vec<NewsItem>) -> Self {
        self.news = items;
        self
    }

    /// Set the occupancy reported for the main service.
    ///
    /// The recorded session sends `max(0, online - 1)`, excluding the asking
    /// client from its own count.
    pub fn report_online(&mut self, online: u32) {
        if let Some(main) = self.servers.iter_mut().find(|s| s.role == ServerRole::Main) {
            main.occupants = online.saturating_sub(1).min(u16::MAX as u32) as u16;
        }
    }
}
