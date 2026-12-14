//! Every service, in one process.
//!
//! Servers for these titles commonly run this way, five ports in one process.
//! Until now this
//! project only had a binary for the news service, which made a memory
//! comparison against them meaningless in a direction that happened to flatter
//! us.
//!
//! # Two runtimes, not one
//!
//! The lobby services share a `World`. A player on the main service and the same
//! player on the network-menu service are one session, so the state has to be
//! shared, and one runtime owning it is what makes that true without locking.
//!
//! The news service gets its own runtime with an empty `World`. It answers every
//! request from configuration and holds no session state, so giving it a share of
//! the lobby state would only couple two things that have nothing to say to each
//! other.
//!
//! # Ports are not configurable
//!
//! Every game in this family hardcodes them, so a deployment that moves one has
//! a client that cannot find it. They are constants in `pes_proto::ports` for
//! that reason.

use std::net::SocketAddr;

use pes_era_fixedbinary::profile_pes2008::Pes2008Profile;
use pes_era_fixedbinary::profile_pes2009::Pes2009Profile;
use pes_era_fixedbinary::profile_pes5::Pes5Profile;
use pes_era_fixedbinary::Pes6Profile;
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::{AccountProfile, Block, Context, GateProfile, GateServer, ServerListReply};
use pes_proto::{ports, Title, DEFAULT_MAX_BODY};
use pes_runtime::runtime::{
    read_loop, register_as, stateless_loop, write_loop_for, Runtime, RuntimeHandle,
};
use pes_runtime::Outbox;
use pes_runtime::TitleProfile;
use pes_service_gate::http::{serve_connection_blocking, HttpGate, InfoFiles};
use pes_service_gate::{NewsConfig, NewsItem, NewsProfile, SystemClock};
use pes_world::world::{LobbyConfig, LOBBY_TYPE_DEFAULT};
use pes_world::{ConnId, World};
use tokio::net::TcpListener;

/// Connections queued to the runtime before it is considered overloaded.
const QUEUE_DEPTH: usize = 4096;

/// Lobbies for one title, from configuration or from the built-in set.
///
/// A lobby belongs to exactly one title. Players of different titles cannot play
/// each other whatever the wire says, so a shared lobby could only produce
/// matches that desynchronise; `Title::can_share_lobby_with` is where that is
/// decided once.
/// Lobbies for every title this deployment serves.
///
/// One `World` holds them all, and a lobby belongs to exactly one title: players
/// of different titles cannot play each other whatever the wire says, so a shared
/// lobby could only produce matches that desynchronise. Ids are unique across
/// titles because the World keys on them globally.
fn all_lobbies(config: &config::Config) -> Vec<LobbyConfig> {
    let mut out: Vec<LobbyConfig> = Vec::new();
    for entry in &config.titles {
        let Some(title) = Title::from_str(&entry.title) else {
            continue;
        };
        let base = out.len() as u16;
        for (i, mut lobby) in lobbies_for(title, &entry.lobbies).into_iter().enumerate() {
            lobby.id = pes_world::ids::LobbyId(base + i as u16 + 1);
            out.push(lobby);
        }
    }
    out
}

/// Each configured lobby's switches, under the id [`all_lobbies`] gives it.
fn all_lobby_flags(
    config: &config::Config,
) -> Vec<(pes_world::ids::LobbyId, pes_world::world::LobbyFlags)> {
    let mut out = Vec::new();
    let mut base = 0u16;
    for entry in &config.titles {
        let Some(title) = Title::from_str(&entry.title) else {
            continue;
        };
        let count = lobbies_for(title, &entry.lobbies).len() as u16;
        for (i, lobby) in entry.lobbies.iter().enumerate() {
            out.push((pes_world::ids::LobbyId(base + i as u16 + 1), lobby.flags()));
        }
        base += count;
    }
    out
}

fn lobbies_for(title: Title, configured: &[config::LobbyConfigFile]) -> Vec<LobbyConfig> {
    if configured.is_empty() {
        return (1..=4)
            .map(|i| LobbyConfig {
                id: pes_world::ids::LobbyId(i),
                name: format!("Lobby {i}"),
                capacity: 100,
                max_rooms: 40,
                type_code: lobby_type(title),
                title,
            })
            .collect();
    }
    configured
        .iter()
        .enumerate()
        .map(|(i, l)| LobbyConfig {
            id: pes_world::ids::LobbyId(i as u16 + 1),
            name: l.name.clone(),
            capacity: l.capacity,
            max_rooms: l.max_rooms,
            type_code: l.type_code().unwrap_or_else(|| lobby_type(title)),
            title,
        })
        .collect()
}

/// The type code a title's lobby list gives an ordinary lobby. PES 2009's
/// replayed list gives every lobby `0x1f` where PES6's lobby list sends
/// `0x5f`; see `pes_era_fixedbinary::pes2009::LOBBY_TYPE`.
fn lobby_type(title: Title) -> u8 {
    match title {
        // PES 2008 takes PES 2009's (CHOSEN; its lobby list's type byte is
        // not read).
        Title::Pes2008 | Title::Pes2009 => pes_era_fixedbinary::pes2009::LOBBY_TYPE,
        _ => LOBBY_TYPE_DEFAULT,
    }
}

/// Where `title`'s lobbies start in the World's id space: the id of its first
/// lobby, less one. See `Pes2009Profile::with_lobby_offset`.
fn lobby_offset(lobbies: &[LobbyConfig], title: Title) -> u16 {
    lobbies
        .iter()
        .find(|l| l.title == title)
        .map(|l| l.id.0.saturating_sub(1))
        .unwrap_or(0)
}

fn news_config(
    title: Title,
    advertise: &str,
    name: &str,
    ranking_base: Option<&str>,
    lobby: u16,
    menu: u16,
    account: u16,
) -> NewsConfig {
    let config =
        NewsConfig::single_host(title, advertise, name, lobby, menu, account).with_news(vec![
            NewsItem::new(
                "SYSTEM",
                &format!(
                    "An open-source {} server. See github.com/lazanet/revo-server.",
                    title.spec().display
                ),
            ),
        ]);
    match ranking_base {
        Some(base) => config.with_ranking_base(base),
        None => config,
    }
}

/// Accept connections on `port` and feed them to `handle`.
///
/// One task per listener, one task per connection, and the profile is rebuilt
/// per connection because it is a few words and rebuilding it is cheaper than
/// sharing it behind a pointer.
async fn serve<P, F>(net: &Net, port: u16, handle: RuntimeHandle, make: F) -> std::io::Result<()>
where
    P: TitleProfile + Send + Sync + 'static,
    F: Fn() -> P + Send + Sync + Clone + 'static,
{
    accept_on(net, port, handle, move |_, _| make(), true, None).await
}

/// [`serve`] for a gate: a banned address is let in, to be shown the gate's
/// notice rather than a closed connection.
async fn serve_gate<P, F>(
    net: &Net,
    port: u16,
    handle: RuntimeHandle,
    make: F,
) -> std::io::Result<()>
where
    P: TitleProfile + Send + Sync + 'static,
    F: Fn(SocketAddr) -> P + Send + Sync + Clone + 'static,
{
    accept_on(net, port, handle, move |peer, _| make(peer), false, None).await
}

/// [`serve`], for a profile that has to know the address each connection
/// came from.
async fn serve_with_peer<P, F>(
    net: &Net,
    port: u16,
    handle: RuntimeHandle,
    make: F,
) -> std::io::Result<()>
where
    P: TitleProfile + Send + Sync + 'static,
    F: Fn(SocketAddr) -> P + Send + Sync + Clone + 'static,
{
    accept_on(net, port, handle, move |peer, _| make(peer), true, None).await
}

/// Bind a gate port that several titles dial, once, and give each connection
/// the profile of the title it is identified as. See
/// `pes_service_gate::gate_detect` for how.
async fn serve_shared_gate<P, F>(
    net: &Net,
    plan: &config::SharedGatePlan,
    detect: pes_service_gate::gate_detect::DetectConfig,
    sightings: std::sync::Arc<pes_service_gate::gate_detect::Sightings>,
    handle: RuntimeHandle,
    make: F,
) -> std::io::Result<()>
where
    P: TitleProfile + Send + Sync + 'static,
    F: Fn(Title) -> P + Send + Sync + Clone + 'static,
{
    tracing::info!(
        port = plan.port,
        titles = %plan.group.titles.iter().map(|t| t.as_str()).collect::<Vec<_>>().join(", "),
        default = %plan.group.default,
        "one gate listener for several titles; each connection is identified",
    );
    let shared = pes_service_gate::gate_detect::SharedGate {
        group: plan.group.clone(),
        config: detect,
        sightings,
    };
    accept_on(
        net,
        plan.port,
        handle,
        move |_, chosen| make(chosen.expect("a shared gate chooses a title")),
        true,
        Some(Identify::Gate(shared)),
    )
    .await
}

/// How a listener that several titles dial finds the title of a connection.
#[derive(Clone)]
enum Identify {
    /// A gate port: from the first request's build.
    Gate(pes_service_gate::gate_detect::SharedGate),
    /// An account, menu, lobby or chat port: from the first frame.
    Service(pes_service_gate::service_detect::SharedService),
}

/// One profile builder for a title's connections on a shared service port.
type ServiceMaker = std::sync::Arc<dyn Fn(SocketAddr) -> pes_runtime::BoxedProfile + Send + Sync>;

/// The service ports several titles dial, and the profile each title serves on
/// them. A title's listener is registered here while its profile is built, and
/// the one listener each port gets is bound once every title has had its say.
struct ServiceShares {
    plans: Vec<config::SharedServicePlan>,
    makers: Vec<(u16, Title, ServiceMaker)>,
}

impl ServiceShares {
    fn new(plans: Vec<config::SharedServicePlan>) -> Self {
        Self {
            plans,
            makers: Vec::new(),
        }
    }

    fn is_shared(&self, listener: &config::Listener) -> bool {
        !listener.own
            && listener.role != pes_proto::ServiceRole::Gate
            && self.plans.iter().any(|p| p.port == listener.port)
    }

    /// Serve `listener` with `make`, or keep `make` for the shared listener
    /// its port gets.
    async fn serve<P, F>(
        &mut self,
        net: &Net,
        listener: &config::Listener,
        handle: RuntimeHandle,
        make: F,
    ) -> std::io::Result<()>
    where
        P: TitleProfile + Send + Sync + 'static,
        F: Fn(SocketAddr) -> P + Send + Sync + Clone + 'static,
    {
        if !self.is_shared(listener) {
            return serve_with_peer(net, listener.port, handle, make).await;
        }
        self.makers.push((
            listener.port,
            listener.title,
            std::sync::Arc::new(move |peer| pes_runtime::BoxedProfile::new(make(peer))),
        ));
        Ok(())
    }

    /// Bind each shared port once.
    async fn bind(
        &self,
        net: &Net,
        detect: pes_service_gate::gate_detect::DetectConfig,
        handle: RuntimeHandle,
    ) -> std::io::Result<()> {
        for plan in &self.plans {
            let makers: Vec<(Title, ServiceMaker)> = self
                .makers
                .iter()
                .filter(|(port, _, _)| *port == plan.port)
                .map(|(_, title, make)| (*title, make.clone()))
                .collect();
            tracing::info!(
                port = plan.port,
                role = plan.role.as_str(),
                titles = %plan.group.titles.iter().map(|t| t.as_str()).collect::<Vec<_>>().join(", "),
                default = %plan.group.default,
                "one {} listener for several titles; each connection is identified",
                plan.role.as_str(),
            );
            let shared = pes_service_gate::service_detect::SharedService {
                group: plan.group.clone(),
                config: detect,
                sightings: net.sightings.clone(),
            };
            let default = plan.group.default;
            let make = move |peer: SocketAddr, title: Option<Title>| {
                let title = title.expect("a shared service chooses a title");
                let (_, make) = makers
                    .iter()
                    .find(|(t, _)| *t == title)
                    .or_else(|| makers.iter().find(|(t, _)| *t == default))
                    .or_else(|| makers.first())
                    .expect("a shared service has a profile for each of its titles");
                make(peer)
            };
            accept_on(
                net,
                plan.port,
                handle.clone(),
                make,
                true,
                Some(Identify::Service(shared)),
            )
            .await?;
        }
        Ok(())
    }
}

/// Bind `port` and run a connection per client on it. `refuse_banned`
/// closes a banned address's connections at once. A `shared` gate names the
/// title of each connection to `make`, from the connection's first request.
async fn accept_on<P, F>(
    net: &Net,
    port: u16,
    handle: RuntimeHandle,
    make: F,
    refuse_banned: bool,
    shared: Option<Identify>,
) -> std::io::Result<()>
where
    P: TitleProfile + Send + Sync + 'static,
    F: Fn(SocketAddr, Option<Title>) -> P + Send + Sync + Clone + 'static,
{
    let addr = SocketAddr::new(net.bind, port);
    // The port is put in the error. A bare "address already in use" from a
    // process that binds a dozen listeners names neither which one nor which
    // service, and the usual cause is this server asking for the same port
    // twice rather than another process holding it.
    let listener = TcpListener::bind(addr).await.map_err(|e| {
        std::io::Error::new(
            e.kind(),
            format!("binding {port} ({}): {e}", ports::service_name(port)),
        )
    })?;
    tracing::info!(%port, service = ports::service_name(port), "listening");

    let limits = net.limits.clone();
    let access = net.access.clone();
    let idle = net.game_idle;
    let keepalive = net.keepalive;
    let accepting = net.accepting.clone();
    let geoip = net.geoip.clone();
    let auth = net.auth.clone().filter(|_| refuse_banned);
    // A gate port that belongs to one title notes each address that dials it,
    // which is what tells a shared service port the title of the address's
    // later connections. A gate that identifies its own connections notes
    // them itself.
    let gate_title = net
        .gate_titles
        .get(&port)
        .copied()
        .filter(|_| shared.is_none());
    let sightings = net.sightings.clone();
    tokio::spawn(async move {
        // Connection ids are unique per listener run. They are the World's key
        // for a session, so two listeners must not hand out the same one; the
        // port is folded in to keep them apart.
        let mut next = (port as u64) << 32;
        loop {
            let (sock, peer) =
                pes_service_gate::net::accept(&listener, ports::service_name(port)).await;
            // A graceful shutdown in progress: the socket is accepted (there
            // is no way to refuse it earlier than this without closing the
            // listener outright, which would make the port itself disappear
            // mid-shutdown) and then dropped at once, so a client sees a
            // closed connection rather than one that hangs.
            if !accepting.is_open() {
                continue;
            }
            let Some(permit) =
                pes_service_gate::net::admit(&limits, peer, ports::service_name(port))
            else {
                continue;
            };
            if refuse_banned && access.is_banned(peer.ip()) {
                tracing::info!(%peer, port, "banned address refused");
                continue;
            }
            // Maintenance mode closes every game connection as it arrives;
            // the gate stays open to say why.
            if refuse_banned && access.in_maintenance() {
                tracing::info!(%peer, port, "refused: maintenance mode");
                continue;
            }
            let own_note = gate_title.map(|title| sightings.track(peer.ip(), title));
            sock.set_nodelay(true).ok();
            if !keepalive.is_zero() {
                socket2::SockRef::from(&sock)
                    .set_tcp_keepalive(&socket2::TcpKeepalive::new().with_time(keepalive))
                    .ok();
            }
            next += 1;
            let conn = ConnId(next);
            let h = handle.clone();
            let make = make.clone();
            let geo = geoip.clone();
            let auth = auth.clone();
            let shared = shared.clone();
            tokio::spawn(async move {
                // Held for the connection's life: the note this address's
                // title left ends shortly after the connection does.
                let mut note = own_note;
                if let Some(auth) = auth {
                    let ip = peer.ip();
                    let allowed = tokio::task::spawn_blocking(move || auth.allows(ip))
                        .await
                        .unwrap_or(false);
                    if !allowed {
                        tracing::info!(%peer, port, "refused by the auth url");
                        return;
                    }
                }
                let chosen = match &shared {
                    Some(Identify::Gate(shared)) => {
                        // Peeked, not read: the connection's reader still sees
                        // every byte.
                        let first = pes_service_gate::gate_detect::peek_first_request(
                            &sock,
                            shared.config.peek,
                        )
                        .await;
                        let (verdict, guard) = shared.identify_tracked(peer.ip(), first.as_ref());
                        note = guard;
                        match &verdict.basis {
                            pes_service_gate::gate_detect::Basis::Default(reason) => {
                                tracing::warn!(
                                    %peer, port, title = %verdict.title, reason = %reason,
                                    command = first.as_ref().map_or("", |f| f.command.as_str()),
                                    "shared gate: could not identify the title; using the default",
                                )
                            }
                            basis => tracing::info!(
                                %peer, port, title = %verdict.title, ?basis,
                                command = first.as_ref().map_or("", |f| f.command.as_str()),
                                "shared gate: title identified",
                            ),
                        }
                        Some(verdict.title)
                    }
                    Some(Identify::Service(shared)) => {
                        let first = pes_service_gate::service_detect::peek_first_frame(
                            &sock,
                            shared.config.peek,
                        )
                        .await;
                        let (verdict, guard) = shared.identify_tracked(peer.ip(), first.as_ref());
                        note = guard;
                        let frame = first.as_ref().map(|f| f.describe()).unwrap_or_default();
                        match &verdict.basis {
                            pes_service_gate::gate_detect::Basis::Default(reason) => {
                                tracing::warn!(
                                    %peer, port, title = %verdict.title, reason = %reason, %frame,
                                    "shared service: could not identify the title; using the default",
                                )
                            }
                            basis => tracing::debug!(
                                %peer, port, title = %verdict.title, ?basis, %frame,
                                "shared service: title identified",
                            ),
                        }
                        Some(verdict.title)
                    }
                    None => None,
                };
                let _note = note;
                let profile = make(peer, chosen);
                // A player in a match plays peer to peer and sends nothing
                // here, so the silence limit does not run while it lasts.
                let hold: pes_service_gate::net::Hold = {
                    let h = h.clone();
                    std::sync::Arc::new(move || h.in_match(conn))
                };
                let (rd, wr) = pes_service_gate::net::idle_split(sock, idle, Some(hold));
                if profile.is_stateless() {
                    // Never touches the runtime, so it scales across cores.
                    stateless_loop(rd, wr, &profile, DEFAULT_MAX_BODY, Outbox::default()).await;
                    drop(permit);
                    return;
                }
                // Registered as the title this listener serves, so the
                // dispatcher renders through the right profile. Defaulting it is
                // what let a PES5 connection render as PES6.
                let Some(rx) = register_as(&h, conn, profile.variant()).await else {
                    return;
                };
                let continent = geo.as_ref().and_then(|g| g.continent(peer.ip()));
                h.try_send(pes_runtime::RuntimeMsg::Command(
                    pes_world::Command::PeerAddress {
                        conn,
                        address: peer.ip(),
                        continent,
                    },
                ));
                // The write half is what outlives the read half, so it is what
                // holds the connection's place in the count.
                tokio::spawn(async move {
                    write_loop_for(conn, wr, rx).await;
                    drop(permit);
                });
                read_loop(rd, conn, &profile, &h, DEFAULT_MAX_BODY).await;
            });
        }
    });
    Ok(())
}

/// What every TCP listener shares: where to bind, how many connections to
/// hold, and how long to keep a quiet one. See [`config::LimitsConfig`].
#[derive(Clone)]
struct Net {
    /// The access rules; a banned address is refused at accept on every
    /// game service (the gate shows it a notice instead).
    access: std::sync::Arc<pes_era_fixedbinary::access::AccessPolicy>,
    bind: std::net::IpAddr,
    web_bind: std::net::IpAddr,
    limits: std::sync::Arc<pes_service_gate::limit::ConnectionLimits>,
    game_idle: std::time::Duration,
    keepalive: std::time::Duration,
    http_timeout: std::time::Duration,
    /// Closed once a graceful shutdown starts, so every accept loop stops
    /// admitting new connections without needing to know shutdown is
    /// happening for any other reason. See `ops::Accepting`.
    accepting: ops::Accepting,
    /// The continent table for lobbies kept to some continents, where the
    /// deployment names one (`[geoip] database`).
    geoip: Option<std::sync::Arc<geoip::GeoIp>>,
    /// The operator's address check, `[access] auth_url`.
    auth: Option<auth_hook::AuthHook>,
    /// Which title dialled which address lately, for the ports that tell
    /// titles apart per connection.
    sightings: std::sync::Arc<pes_service_gate::gate_detect::Sightings>,
    /// The title of each gate port that belongs to one title. A port two
    /// titles dial is left out: its listener identifies the connection.
    gate_titles: std::sync::Arc<std::collections::HashMap<u16, Title>>,
    /// `[web] trusted_proxies`, believed for the game HTTP listeners too: a
    /// reverse proxy that serves the games' port 80 hands them its clients'
    /// addresses in `X-Forwarded-For`.
    http_proxies: Vec<std::net::IpAddr>,
}

/// The title of every gate port a single title dials.
fn gate_titles(listeners: &[config::Listener]) -> std::collections::HashMap<u16, Title> {
    let mut by_port: std::collections::HashMap<u16, Option<Title>> = Default::default();
    for l in listeners
        .iter()
        .filter(|l| l.role == pes_proto::ServiceRole::Gate)
    {
        by_port
            .entry(l.port)
            .and_modify(|t| {
                if *t != Some(l.title) {
                    *t = None;
                }
            })
            .or_insert(Some(l.title));
    }
    by_port
        .into_iter()
        .filter_map(|(port, title)| title.map(|t| (port, t)))
        .collect()
}

impl Net {
    fn from_config(config: &config::Config) -> Result<Self, config::ConfigError> {
        Ok(Self {
            access: std::sync::Arc::new({
                let policy = pes_era_fixedbinary::access::AccessPolicy::new(
                    Vec::new(),
                    config.access.max_users,
                    config.access.one_login_per_account && !config.access.replace_duplicate_login,
                    config.access.require_roster_hash,
                )
                .with_ip_pinning(config.access.pin_login_ip)
                .with_server_name(&config.server_name);
                for entry in config.access.banned() {
                    policy.ban_entry(&entry);
                }
                policy
            }),
            bind: config.bind_addr()?,
            web_bind: config.web_bind_addr()?,
            limits: pes_service_gate::limit::ConnectionLimits::new(
                config.limits.max_connections,
                config.limits.max_connections_per_ip,
            ),
            game_idle: config.limits.game_idle(),
            keepalive: std::time::Duration::from_secs(config.limits.tcp_keepalive_secs),
            http_timeout: config.limits.http_request(),
            accepting: ops::Accepting::default(),
            auth: auth_hook::AuthHook::new(&config.access.auth_url),
            sightings: sighting_store::open(
                &config.database,
                config.gate_detect.detect().session,
            ),
            gate_titles: std::sync::Arc::new(gate_titles(&config.listeners()?)),
            http_proxies: config.web.trusted_proxy_addrs(),
            geoip: (!config.geoip.database.trim().is_empty()).then(|| {
                match geoip::GeoIp::load(config.geoip.database.trim()) {
                    Ok((table, skipped)) => {
                        tracing::info!(ranges = table.len(), skipped, "continent table loaded");
                        std::sync::Arc::new(table)
                    }
                    Err(e) => {
                        tracing::error!(error = %e, path = %config.geoip.database, "continent table not read; every lobby admits every continent");
                        std::sync::Arc::new(geoip::GeoIp::default())
                    }
                }
            }),
        })
    }
}

/// The server list a key-value gate hands out, if the deployment asked for one.
///
/// `None` unless `serve_server_list` is on, in which case the gate refuses the
/// request instead. The wire format is settled, confirmed against a recorded
/// session; what a deployment has to get right is its own addresses, and a
/// server that advertises services it does not run sends its clients nowhere.
/// See `pes_era_keyvalue::svrlist`.
///
/// Built from the listeners this process actually bound, so it cannot advertise
/// a service that is not there.
///
/// Which roles this server actually serves, for a key-value title.
///
/// One predicate, used by the listener loop below and by the server list, so the
/// two cannot disagree. They did: `chat` is configurable, went into the server
/// list as `VDPCHAT`, and hit the listener loop's catch-all arm with "no profile
/// for this role of this title yet; not binding". A retail PES 2013 finished its
/// whole registration, was handed that entry, connected to it, and showed
/// "Unable to connect." (observed) - a TCP refusal, with nothing in any log to
/// say which address it had been sent to.
///
/// A server list naming an address nothing answers is worse than a short list:
/// the client believes it and goes there.
/// Titles whose gate session has PES 2014's shape: one chain on every role
/// the server list advertises, the 2014 version reply and URL list. OBSERVED
/// for PES 2015 (`docs/pes2015-2016-bringup.md`); their later commands are
/// PES 2017's (`Title::chain_title`).
fn is_pes2014_shape(title: Title) -> bool {
    matches!(title, Title::Pes2014 | Title::Pes2015 | Title::Pes2016)
}

fn serves_key_value_role(role: pes_proto::ServiceRole) -> bool {
    use pes_proto::ServiceRole::*;
    matches!(role, Gate | Account | Menu | Lobby | Chat)
}

/// The URL list a key-value title's gate hands out, under `base`.
///
/// One place for it so every service that answers `CMD_GET_URLLIST` agrees.
fn gate_urls(title: Title, base: &str) -> Vec<pes_era_keyvalue::gateinfo::UrlEntry> {
    use pes_era_keyvalue::gateinfo as gi;
    match title {
        Title::Pes2021 => gi::generation_urls(base, ""),
        Title::Pes2020 => gi::generation_urls(base, gi::PES2020_URL_PREFIX),
        Title::Pes2017 => gi::generation_urls(base, gi::PES2017_URL_PREFIX),
        Title::Pes2018 => gi::generation_urls(base, gi::PES2018_URL_PREFIX),
        Title::Pes2019 => gi::generation_urls(base, gi::PES2019_URL_PREFIX),
        Title::Pes2011 => gi::pes2011_urls(base),
        Title::Pes2012 => gi::pes2012_urls(base),
        Title::Pes2010 => gi::pes2010_urls(base),
        // CHOSEN for PES 2015 and PES 2016: PES 2014's list, the closest read so far.
        Title::Pes2014 => gi::pes2014_urls(base),
        Title::Pes2015 => gi::pes2015_urls(base),
        Title::Pes2016 => gi::pes2016_urls(base),
        _ => gi::pes2013_urls(base),
    }
}

fn key_value_server_list(
    config: &config::Config,
    title: Title,
    listeners: &[config::Listener],
    advertise: &str,
) -> Option<ServerListReply> {
    let entry = config
        .titles
        .iter()
        .find(|t| Title::from_str(&t.title) == Some(title))?;
    if !entry.serve_server_list {
        return None;
    }

    // The 2021 generation multiplexes its contexts onto the gate's own port: a
    // retail server advertises GATE, ACCOUNT and MENU with the same svrport, and
    // the client reconnects there and tags each request with the context it
    // wants (observed, in corpus/pes2021/raw/). Building this from the bound
    // listeners like the older titles would advertise three different ports and
    // send the client to two that answer nothing.
    //
    // Seam: only the gate context is served on that listener so far, so a
    // request tagged ACCOUNT reaches the catalog's defined refusal rather than
    // an account service. That is visible in the log as a context mismatch,
    // which is the point - it says where the work is.
    if matches!(
        title,
        Title::Pes2021 | Title::Pes2020 | Title::Pes2017 | Title::Pes2018 | Title::Pes2019
    ) {
        // The default gate when one is bound. A title served only on an own
        // gate port (PES 2017 beside PES 2021, whose gate has 10000) is
        // reached through the client hook's move from the game's own port, so
        // that is the port the list names, as for the older titles below.
        let gate_port = listeners
            .iter()
            .find(|l| l.title == title && l.role == pes_proto::ServiceRole::Gate && !l.own)
            .map(|l| l.port)
            .or_else(|| {
                listeners
                    .iter()
                    .any(|l| l.title == title && l.role == pes_proto::ServiceRole::Gate)
                    .then(|| title.spec().gate_port)
                    .flatten()
            })?;
        let servers = [Context::Gate, Context::Account, Context::Menu]
            .into_iter()
            .map(|context| {
                GateServer::new(context, context.svrtype(), advertise, gate_port)
                    // As observed. The older titles' default of 1000 is this
                    // project's own choice and nothing reads it here.
                    .with_occupancy(0, 100)
            })
            .collect();
        return Some(ServerListReply::new(servers));
    }

    // The gate advertises itself. It looks redundant - the client is already
    // connected to the gate when it asks - and leaving it out is what stopped
    // PES 2013 at "Establishing communications": the request names
    // `svrtype="GATE"`, and a reply carrying every other context but that one
    // sends the client back to reconnect and ask again, forever. The recorded
    // reply in corpus/pes2017/reference/gate-session.txt answers the same
    // request with GATE first, so this is the shape the generation expects.
    let servers: Vec<GateServer> = listeners
        .iter()
        // An own port is reached through the client hook's port move from the
        // default, so the list names the default. See `TitleConfig::own_ports`.
        .filter(|l| l.title == title && !l.own)
        // Only roles that get a listener. See `serves_key_value_role`.
        .filter(|l| {
            if serves_key_value_role(l.role) {
                return true;
            }
            tracing::warn!(
                %title,
                role = l.role.as_str(),
                port = l.port,
                "this role has no profile yet, so it is left out of the server list \
                 rather than advertised as an address nothing answers",
            );
            false
        })
        .filter_map(|l| {
            // A role with no `svrtype` cannot appear in this list at all: the
            // field is a closed set of five values the client knows, and there
            // is no spelling for anything else. `matching` is the one this hits.
            // Said out loud rather than dropped, because a configured port that
            // never reaches the client is exactly the kind of silence this
            // project treats as a bug.
            let Some(context) = Context::ALL.iter().copied().find(|c| c.role() == l.role) else {
                tracing::warn!(
                    %title,
                    role = l.role.as_str(),
                    port = l.port,
                    "no svrtype for this role, so it cannot be advertised in the server list",
                );
                return None;
            };
            Some(GateServer::new(
                context,
                context.svrtype(),
                advertise,
                l.port,
            ))
        })
        .collect();
    let list = ServerListReply::new(servers);
    // The client forwards only three of the five contexts, so a list whose
    // entries it all drops is worth saying out loud: it would look served and
    // behave exactly like an empty one.
    if list.forwarded().count() == 0 {
        tracing::warn!(
            %title,
            "serve_server_list is on but no entry is one the client keeps; \
             it forwards only ACCOUNT, MENU and VDPCHAT",
        );
    }
    Some(list)
}

/// The blocks a key-value menu service offers.
///
/// What this era calls a block is what the fixed-binary era calls a lobby, and
/// what the configuration file calls one. The client fetches the list, picks the
/// least-full entry itself and joins it by index, so the server reports
/// occupancy and does not choose.
/// The nation list this deployment offers, or the built-in one.
///
/// Which countries to offer is a deployment's choice, so an empty list in the
/// configuration means "whatever this project ships" rather than "none": a
/// picker with no entries is a screen a player cannot leave.
fn nations_from(settings: &config::Pes2021Settings) -> pes_era_keyvalue::eula::NationList {
    use pes_era_keyvalue::eula::{Nation, NationList};

    if settings.nations.is_empty() {
        return NationList::default();
    }
    let nations: Vec<Nation> = settings
        .nations
        .iter()
        .map(|n| Nation::new(&n.code, &n.name))
        .collect();
    let default = if settings.default_nation.is_empty() {
        nations[0].code.clone()
    } else {
        settings.default_nation.clone()
    };
    if !nations.iter().any(|n| n.code == default) {
        tracing::warn!(
            default_nation = %default,
            "the configured default nation is not one of the nations offered; \
             the client is told a country it cannot pick",
        );
    }
    NationList::new(nations, &default)
}

fn key_value_blocks(config: &config::Config, title: Title) -> Vec<Block> {
    let configured = config
        .titles
        .iter()
        .find(|t| Title::from_str(&t.title) == Some(title))
        .map(|t| t.lobbies.as_slice())
        .unwrap_or(&[]);
    lobbies_for(title, configured)
        .into_iter()
        .map(|l| Block::new(&l.name, l.capacity as u32))
        .collect()
}

/// The engine generation a title's HTTP requests report, where it has been
/// seen: `WinningEleven/12.0` from PES 2013 (the capture in `corpus/pes2013/`)
/// and `WinningEleven/16.0` from PES 2017 (a retail client). Others are left to
/// per-request detection rather than guessed.
fn engine_generation(title: Title) -> Option<u32> {
    match title {
        Title::Pes2013 => Some(12),
        Title::Pes2017 => Some(16),
        _ => None,
    }
}

/// PES 2013's Master League and community HTTP commands, answered from the
/// same records its lobby keeps, and its top menu's division rankings and
/// Online Ranking table from the stored standings. See
/// `pes_era_keyvalue::pes2013_ml::http_document`,
/// `pes_era_keyvalue::pes2013_commu_stats::http_document`,
/// `pes_era_keyvalue::pes2013_division::top_menu_document` and
/// `pes_era_keyvalue::match_records::ranking_document_2013`.
fn ml_documents(
    settings: &pes_era_keyvalue::player_settings::PlayerSettings,
    standings: Option<std::sync::Arc<dyn pes_service_gate::rankings::Standings>>,
    panels: pes_era_keyvalue::pes2013_division::SharedPanels,
) -> pes_service_gate::assets::KeyValueDocuments {
    let settings = settings.clone();
    std::sync::Arc::new(move |path: &str, form: &[(String, String)]| {
        if path.starts_with(pes_era_keyvalue::pes2014_http::PREFIX) {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            let players = standings
                .as_ref()
                .map(|s| s.of_title(Title::Pes2014.as_str()))
                .unwrap_or_default();
            return pes_era_keyvalue::pes2014_http::document(&settings, &players, path, form, now);
        }
        if path == pes_era_keyvalue::pes2013_division::TOP_MENU_PATH {
            let players: Vec<(i64, String, u32)> = standings
                .as_ref()?
                .of_title(Title::Pes2013.as_str())
                .into_iter()
                .map(|e| {
                    (
                        i64::from(e.profile.get() as u32),
                        e.name,
                        e.stats.current_rating(),
                    )
                })
                .collect();
            return Some(pes_era_keyvalue::pes2013_division::top_menu_document(
                &players,
            ));
        }
        if path == pes_era_keyvalue::pes2013_division::TOP_MENU_PATH_2012 {
            let players: Vec<(i64, String, u32)> = standings
                .as_ref()?
                .of_title(Title::Pes2012.as_str())
                .into_iter()
                .map(|e| {
                    (
                        i64::from(e.profile.get() as u32),
                        e.name,
                        e.stats.current_rating(),
                    )
                })
                .collect();
            return Some(
                pes_era_keyvalue::pes2013_division::top_menu_document_2012_with(
                    &players,
                    &panels.get(),
                ),
            );
        }
        let pes2012 = path == pes_era_keyvalue::match_records::RANKING_HTTP_PATH_2012;
        if path == pes_era_keyvalue::match_records::RANKING_HTTP_PATH || pes2012 {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            // No standings kept: an empty table, which the client shows as
            // a ranking with nobody in it.
            let players = match &standings {
                Some(s) if pes2012 => titled_board(s.as_ref(), Title::Pes2012, form, now),
                Some(s) => s.of_title(Title::Pes2013.as_str()),
                None => Vec::new(),
            };
            return pes_era_keyvalue::match_records::ranking_document_2013(
                path, form, &players, now,
            );
        }
        let pes2011 = path == pes_era_keyvalue::match_records::RANKING_HTTP_PATH_2011;
        if path == pes_era_keyvalue::match_records::RANKING_HTTP_PATH_2010 || pes2011 {
            let title = if pes2011 {
                Title::Pes2011
            } else {
                Title::Pes2010
            };
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            let players = standings
                .as_ref()
                .map(|s| titled_board(s.as_ref(), title, form, now))
                .unwrap_or_default();
            return if pes2011 {
                pes_era_keyvalue::match_records::ranking_document_2011(path, form, &players, now)
            } else {
                pes_era_keyvalue::match_records::ranking_document_2010(path, form, &players, now)
            };
        }
        pes_era_keyvalue::pes2013_ml::http_document(&settings, path, form)
            .or_else(|| pes_era_keyvalue::pes2013_commu_stats::http_document(&settings, path, form))
    })
}

/// One title's ranked players for a ranking request: everyone tagged with the
/// title, or for a weekly board (`weekid`, or `type` 9 to 15) the same players
/// by the matches of that week alone.
fn titled_board(
    s: &dyn pes_service_gate::rankings::Standings,
    title: Title,
    form: &[(String, String)],
    now: i64,
) -> Vec<pes_world::records::RankEntry> {
    let titled = s.of_title(title.as_str());
    match pes_era_keyvalue::match_records::RankingAsk::from_fields(form).week {
        Some(week) => {
            let (from, until) = week.span(now);
            let ours: std::collections::HashSet<i32> =
                titled.iter().map(|e| e.profile.get()).collect();
            s.between(from, until)
                .into_iter()
                .filter(|e| ours.contains(&e.profile.get()))
                .collect()
        }
        None => titled,
    }
}

/// Accept HTTP connections on `port` for the key-value era's discovery service.
///
/// A separate accept loop from [`serve`] because nothing about it is the binary
/// protocol: no framing, no profile, no runtime, no connection id. One request
/// per connection, then close.
async fn serve_http(
    net: &Net,
    port: u16,
    bind: Option<SocketAddr>,
    mut gate: HttpGate,
) -> std::io::Result<()> {
    gate.trusted_proxies = net.http_proxies.clone();
    let at = bind.unwrap_or_else(|| SocketAddr::new(net.bind, port));
    let listener = TcpListener::bind(at).await?;
    tracing::info!(port = %at.port(), advertised = %port, bind = %at.ip(), service = "http-discovery", "listening");

    let limits = net.limits.clone();
    let timeout = net.http_timeout;
    let gate = std::sync::Arc::new(gate);
    tokio::spawn(async move {
        loop {
            let (sock, peer) = pes_service_gate::net::accept(&listener, "http").await;
            // A trusted proxy's connections all come from one address, so the
            // per-address cap would throttle every player behind it together;
            // the per-client limits run on the forwarded address instead.
            let permit = if gate.trusted_proxies.contains(&peer.ip()) {
                None
            } else {
                match pes_service_gate::net::admit(&limits, peer, "http") {
                    Some(permit) => Some(permit),
                    None => continue,
                }
            };
            sock.set_nodelay(true).ok();
            let gate = gate.clone();
            tokio::spawn(async move {
                serve_connection_blocking(sock, gate, timeout).await;
                drop(permit);
            });
        }
    });
    Ok(())
}

/// Accept connections on `port` for the account panel.
///
/// The same one-request-then-close shape as [`serve_http`], and the same
/// reader (`pes_service_gate::http::read_request`); the only thing this does
/// differently is route through [`web::WebApp`] instead of an `HttpGate`,
/// because the panel's answers are a browser's business and the discovery
/// service's are a game client's.
async fn serve_web(net: &Net, port: u16, app: web::WebApp) -> std::io::Result<()> {
    let listener = TcpListener::bind(SocketAddr::new(net.web_bind, port)).await?;
    tracing::info!(%port, bind = %net.web_bind, service = "web-panel", "listening");

    let limits = net.limits.clone();
    let timeout = net.http_timeout;
    tokio::spawn(async move {
        loop {
            let (mut sock, peer) = pes_service_gate::net::accept(&listener, "web-panel").await;
            let Some(permit) = pes_service_gate::net::admit(&limits, peer, "web-panel") else {
                continue;
            };
            sock.set_nodelay(true).ok();
            let app = app.clone();
            tokio::spawn(async move {
                use pes_service_gate::http::{HttpError, HttpResponse};
                let response =
                    match pes_service_gate::http::read_request_within(&mut sock, timeout).await {
                        // Off the async runtime's own worker threads: a request
                        // that links a Steam id blocks on `ureq`'s synchronous
                        // HTTPS fetch, and every other request pays only the cost
                        // of a thread hop for it.
                        Ok(request) => {
                            match tokio::task::spawn_blocking(move || app.route(&request)).await {
                                Ok(response) => response,
                                Err(_) => HttpResponse::text(500, "Internal error\n"),
                            }
                        }
                        Err(HttpError::Incomplete | HttpError::TimedOut) => return,
                        Err(HttpError::TooLarge) => HttpResponse::text(413, "Request too large\n"),
                        Err(e) => HttpResponse::text(400, format!("{e}\n")),
                    };
                pes_service_gate::http::write_response(&mut sock, &response, timeout).await;
                drop(permit);
            });
        }
    });
    Ok(())
}

/// Whether to compute the MD5 on packets this server sends.
///
/// On unless `PES_SIGN_OUTBOUND` is set to `0`, `false` or `no`. The field is
/// written either way, zero-filled when this is off, so the frame layout does not
/// move. Inbound packets are verified whatever this returns.
///
/// The reason it is opt-in rather than the default is that the evidence for it is
/// one-directional. A deployed server has sent zeros here for years and clients
/// accept it, so the client does not check the server's digest (inferred). Nothing establishes that every
/// client build in this family behaves that way, and the measured saving is small:
/// see `docs/load-testing.md`. An operator who wants the last few percent can
/// have it, deliberately.
fn sign_outbound() -> bool {
    !matches!(
        std::env::var("PES_SIGN_OUTBOUND").as_deref(),
        Ok("0" | "false" | "no")
    )
}

mod address;
mod auth_hook;
mod backup;
mod captcha;
mod client_config;
mod competitions_config;
mod config;
mod durability;
mod game_files;
mod game_relay;
mod geoip;
mod live_centre;
mod mail;
mod metrics;
mod moderation;
mod myclub;
mod notify;
mod observe;
mod ops;
mod ops_view;
mod pes2011_data;
mod pes2012_data;
mod pes2013_data;
mod pes2014_data;
mod png;
mod rank_pages;
mod relay;
mod relay_probe;
mod sighting_store;
mod sizing;
mod standings;
mod steam_openid;
mod steam_verify;
mod tokens;
mod web;
/// The schedule an admin last saved from the panel, if the database has one.
fn stored_schedule(database: &str) -> Option<String> {
    stored_setting(database, web_schedule::SETTING_KEY)
}

fn stored_setting(database: &str, key: &str) -> Option<String> {
    if database.trim().is_empty() {
        return None;
    }
    pes_storage_sqlite::SqliteStorage::open(database)
        .ok()?
        .setting(key)
        .ok()
        .flatten()
}

mod web_clubs;
mod web_competitions;
mod web_content;
mod web_cups;
mod web_divisions;
mod web_events;
mod web_groups;
mod web_launcher;
mod web_myclub;
mod web_pes4;
mod web_pes6_cups;
mod web_public;
mod web_schedule;
mod web_security;
mod web_site;
mod web_transfers;

/// Where the configuration file lives.
///
/// Absent is not an error: the defaults serve PES6 on its documented ports,
/// which is what this server did before the file existed.
const CONFIG_PATH: &str = "revoserver.toml";

/// What the command line asked for.
enum Cli {
    Run {
        config: Option<String>,
    },
    /// `--create-admin <name>`: bootstrap the first admin account and exit
    /// without starting any service.
    ///
    /// A CLI flag rather than a web panel button because the panel's own admin
    /// screen needs an admin to reach it, and something has to make the first
    /// one before that is true.
    CreateAdmin {
        config: Option<String>,
        name: String,
    },
    /// `backup [<dir>]`: take one online backup of the configured database and
    /// exit, without starting any service. `<dir>` defaults to
    /// [`config::BackupConfig::dir`], so a deployment that already configured
    /// scheduled backups can run the same thing by hand with no arguments.
    Backup {
        config: Option<String>,
        dir: Option<String>,
    },
    /// `--extract-gamedata <title> <install dir> <out dir>`: write the few
    /// files the myClub catalogue reads out of an operator's install and exit.
    ExtractGamedata {
        title: String,
        install: String,
        out: String,
    },
}

/// Where the configuration comes from, and what else the command line can ask
/// for.
///
/// `--config <path>` wins over `PES_CONFIG`, which wins over the built-in path.
/// Anything else is refused by name. An earlier version parsed no arguments at
/// all, so `--config foo.toml` was accepted and ignored and the server came up on
/// a completely different configuration without a word. An operator debugging
/// that would be reading the wrong file.
fn parse_args() -> std::io::Result<Cli> {
    let mut args = std::env::args().skip(1).peekable();
    // `backup` is a positional subcommand, checked before anything else so
    // `revoserver backup` need not look like a flag, and only when it is the
    // very first argument, so `revoserver --config x.toml` still means "run".
    if args.peek().map(String::as_str) == Some("backup") {
        args.next();
        let mut from_flag = None;
        let mut dir = None;
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--config" | "-c" => {
                    from_flag = Some(args.next().ok_or_else(|| {
                        std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            "--config needs a path",
                        )
                    })?);
                }
                "--help" | "-h" => {
                    println!(
                        "revoserver backup [<dir>] [--config <path>]\n\n\
                         Takes one online snapshot of the configured database and exits\n\
                         without starting any service. <dir> defaults to the configured\n\
                         [backup] dir.",
                    );
                    std::process::exit(0);
                }
                _ if dir.is_none() && !arg.starts_with('-') => dir = Some(arg),
                other => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        format!("unknown argument {other:?} to backup; try --help"),
                    ));
                }
            }
        }
        return Ok(Cli::Backup {
            config: from_flag,
            dir,
        });
    }

    let mut from_flag = None;
    let mut create_admin = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--extract-gamedata" => {
                let mut next = |what: &str| {
                    args.next().ok_or_else(|| {
                        std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            format!("--extract-gamedata needs <title> <install dir> <out dir>; missing the {what}"),
                        )
                    })
                };
                let (title, install, out) =
                    (next("title")?, next("install dir")?, next("out dir")?);
                return Ok(Cli::ExtractGamedata {
                    title,
                    install,
                    out,
                });
            }
            "--config" | "-c" => {
                from_flag = Some(args.next().ok_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::InvalidInput, "--config needs a path")
                })?);
            }
            "--create-admin" => {
                create_admin = Some(args.next().ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "--create-admin needs a name",
                    )
                })?);
            }
            "--help" | "-h" => {
                println!(
                    "pes-server [--config <path>]\n\
                     revoserver --create-admin <name> [--config <path>]\n\
                     revoserver backup [<dir>] [--config <path>]\n\
                     revoserver --extract-gamedata <title> <install dir> <out dir>\n\n\
                     Configuration is read from --config, else $PES_CONFIG, else {CONFIG_PATH}.\n\
                     A missing file means the built-in default, which serves PES6 and WE2007\n\
                     on their documented ports.\n\n\
                     --create-admin grants an account the web panel's admin role, creating\n\
                     it first if the name is not already registered. The password comes\n\
                     from $PES_ADMIN_PASSWORD, or is read from stdin if that is unset.\n\n\
                     backup takes one online snapshot of the configured database and exits.\n\
                     <dir> defaults to the configured [backup] dir.\n\n\
                     --extract-gamedata writes the few files myClub reads from your own game\n\
                     install (title: pes2015 to pes2021) into <out dir>, merged with the update\n\
                     packs. Point the matching [myclub] pesNNNN_pesdb_dir (pesdb_dir for\n\
                     pes2021) at <out dir>.",
                );
                std::process::exit(0);
            }
            other => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("unknown argument {other:?}; try --help"),
                ));
            }
        }
    }
    Ok(match create_admin {
        Some(name) => Cli::CreateAdmin {
            config: from_flag,
            name,
        },
        None => Cli::Run { config: from_flag },
    })
}

fn config_path(from_flag: Option<String>) -> String {
    from_flag
        .or_else(|| std::env::var("PES_CONFIG").ok())
        .unwrap_or_else(|| CONFIG_PATH.into())
}

fn load_config(from_flag: Option<String>) -> std::io::Result<config::Config> {
    let path = config_path(from_flag);
    match std::fs::read_to_string(&path) {
        Ok(text) => config::Config::from_toml(&text)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(config::Config::default()),
        Err(e) => Err(e),
    }
}

/// The panel refuses a password under eight characters everywhere else, and
/// the first admin is the account that can do the most.
fn check_admin_password(password: &str) -> Result<(), &'static str> {
    if password.is_empty() {
        return Err("empty password refused");
    }
    if password.len() < 8 {
        return Err("an admin password is at least 8 characters");
    }
    Ok(())
}

/// `--create-admin <name>`: grant the admin flag, creating the account first
/// if needed. Reads the same [`config::Config::database`] the server itself
/// would open, so this always acts on the deployment it is run beside.
fn create_admin(config: &config::Config, name: &str) -> std::io::Result<()> {
    let password = std::env::var("PES_ADMIN_PASSWORD").ok().unwrap_or_else(|| {
        eprint!("password for {name:?}: ");
        use std::io::Write;
        std::io::stderr().flush().ok();
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).ok();
        line.trim_end_matches(['\n', '\r']).to_string()
    });
    if let Err(why) = check_admin_password(&password) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, why));
    }
    let path = if config.database.trim().is_empty() {
        "pes.db"
    } else {
        &config.database
    };
    let mut identity = pes_storage_sqlite::SqliteIdentity::open(path)
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    let id = match identity.account_by_username(name) {
        Ok(Some(existing)) => {
            identity
                .set_password(existing.id, &password)
                .map_err(|e| std::io::Error::other(e.to_string()))?;
            existing.id
        }
        Ok(None) => identity
            .register(name, &password)
            .map_err(|e| std::io::Error::other(e.to_string()))?,
        Err(e) => return Err(std::io::Error::other(e.to_string())),
    };
    identity
        .set_admin(id, true)
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    println!("{name:?} is now an admin (id {}), in {path}", id.get());
    Ok(())
}

/// `revoserver backup [<dir>]`: one online snapshot, then exit. Reads the
/// same [`config::Config::database`] the server itself would open, the same
/// way `--create-admin` does, so it always acts on the deployment it runs
/// beside rather than needing its own copy of that setting.
fn run_backup(config: &config::Config, dir: Option<String>) -> std::io::Result<()> {
    if config.database.trim().is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "database is empty; nothing to back up",
        ));
    }
    let dir = dir.unwrap_or_else(|| config.backup.dir.clone());
    if dir.trim().is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "no directory given and [backup] dir is not configured",
        ));
    }
    let path = backup::backup_now(
        &config.database,
        std::path::Path::new(&dir),
        config.backup.keep,
    )?;
    println!("backed up {} to {}", config.database, path.display());
    Ok(())
}

/// Keep large short-lived buffers out of the heap.
///
/// A key-value lobby push is as large as the lobby and goes to every occupant
/// at once, so a burst holds a lobby-sized buffer per connection. glibc raises
/// its mmap threshold each time it frees a mapped block, which moves those
/// buffers into the heap, where they fragment it and are never returned: 400
/// players in one lobby kept 86 MB resident against 31 MB with a fixed
/// threshold (OBSERVED, `docs/load-testing.md`). Setting the threshold turns
/// the adjustment off. The values are CHOSEN.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn tune_allocator() {
    // SAFETY: `mallopt` only changes allocator parameters, and this runs before
    // any thread is started.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 64 * 1024);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 128 * 1024);
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn tune_allocator() {}

fn extract_gamedata(title: &str, install: &str, out: &str) -> std::io::Result<()> {
    let written = pes_gamedata::extract(
        title,
        std::path::Path::new(install),
        std::path::Path::new(out),
    )
    .map_err(|e| std::io::Error::other(e.to_string()))?;
    let total: u64 = written.iter().map(|(_, n)| n).sum();
    for (name, size) in &written {
        println!("{name:<24} {size:>10} bytes");
    }
    println!("{} files, {total} bytes in {out}", written.len());
    Ok(())
}

fn main() -> std::io::Result<()> {
    tune_allocator();
    let cli = parse_args()?;
    if let Cli::ExtractGamedata {
        title,
        install,
        out,
    } = &cli
    {
        return extract_gamedata(title, install, out);
    }
    let (from_flag, admin_name, backup) = match cli {
        Cli::ExtractGamedata { .. } => unreachable!("handled above"),
        Cli::Run { config } => (config, None, None),
        Cli::CreateAdmin { config, name } => (config, Some(name), None),
        Cli::Backup { config, dir } => (config, None, Some(dir)),
    };
    if let Some(dir) = backup {
        let config = load_config(from_flag)?;
        return run_backup(&config, dir);
    }
    if let Some(name) = admin_name {
        let config = load_config(from_flag)?;
        return create_admin(&config, &name);
    }
    let mut config = load_config(from_flag)?;
    // Environment variables still win, because they are what a container sets
    // and because every deployment used them before the file existed.
    if let Ok(ip) = std::env::var("PES_ADVERTISE_IP") {
        config.advertise_ip = ip;
    }
    // Asked before anything is built from it; every service hands this
    // address out.
    if config.advertise_ip.trim().eq_ignore_ascii_case("auto") {
        let url = config.advertise_ip_url.clone();
        let ip = address::detect_with(|| address::fetch(&url), std::thread::sleep);
        eprintln!("advertise_ip = auto: {ip}");
        config.advertise_ip = ip.to_string();
    }
    if std::env::var("PES_SIGN_OUTBOUND").is_ok() {
        config.sign_outbound = sign_outbound();
    }
    let machine = sizing::detect();
    let auto = sizing::derive(machine);
    let env_usize = |name: &str| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
    };
    // Order of precedence: environment, then the config file, then the size
    // derived from the machine. Zero at any level means "not set".
    let pick = |env: &str, configured: usize, derived: usize| match env_usize(env) {
        Some(n) if n != 0 => n,
        _ if configured != 0 => configured,
        _ => derived,
    };
    config.workers = pick("PES_WORKERS", config.workers, auto.workers);
    let workers = config.workers;
    let slots = pick("PES_ARGON2_SLOTS", config.argon2_slots, auto.argon2_slots);
    pes_identity::password::configure(slots, None);
    let blocking = pick(
        "PES_BLOCKING_THREADS",
        config.blocking_threads,
        auto.blocking_threads,
    );
    eprintln!(
        "sizing: detected {} cpu, {} MiB; workers {workers}, argon2_slots {slots} ({} MiB of hash blocks), blocking_threads {blocking}",
        machine.cpus,
        machine.memory_bytes / (1024 * 1024),
        slots as u64 * sizing::ARGON2_BLOCK_BYTES / (1024 * 1024),
    );
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .max_blocking_threads(blocking)
        .enable_all()
        .build()?
        .block_on(run(config))
}

/// What `CMD_GET_AVATAR_HTTP` reads: the avatar `CMD_SET_AVATAR` kept, from
/// the store the 2017/2021 settings handler writes it into.
fn avatar_source(
    settings: &pes_era_keyvalue::player_settings::PlayerSettings,
) -> pes_service_gate::assets::AvatarSource {
    let settings = settings.clone();
    std::sync::Arc::new(move |pid| {
        settings.get(pid, pes_era_keyvalue::pes2021_settings::AVATAR_KEY)
    })
}

/// What the present box and the Konami ID API read: the eFootball points the
/// myClub economy keeps in the player's wallet record (0 without one), and,
/// with the economy on, its own HTTP commands, which change the same records
/// (`pes_era_keyvalue::pes2021_myclub_presents`).
fn account_state(
    settings: &pes_era_keyvalue::player_settings::PlayerSettings,
    economy: &Option<pes_era_keyvalue::pes2021_myclub_book::SharedEconomy>,
) -> pes_service_gate::account_services::AccountState {
    let points = settings.clone();
    let myclub = economy.clone().map(|econ| {
        let settings = settings.clone();
        let answer: pes_service_gate::account_services::MyClubAnswer =
            std::sync::Arc::new(move |msgid: &str, fields: &[(String, String)]| {
                pes_era_keyvalue::pes2021_myclub_presents::http_answer(
                    &econ, &settings, msgid, fields,
                )
            });
        answer
    });
    pes_service_gate::account_services::AccountState {
        efootball_points: Some(std::sync::Arc::new(move |pid| {
            points
                .field(
                    pid,
                    pes_era_keyvalue::pes2021_myclub_book::WALLET_KEY,
                    "efp",
                )
                .and_then(|v| v.parse().ok())
                .unwrap_or(0)
        })),
        efp_store_open: economy
            .as_ref()
            .is_some_and(|e| !e.catalogue.config.store.is_empty()),
        efp_store_open_now: economy.as_ref().map(|e| {
            let e = e.clone();
            std::sync::Arc::new(move || !e.products().is_empty())
                as std::sync::Arc<dyn Fn() -> bool + Send + Sync>
        }),
        myclub,
    }
}

async fn run(config: config::Config) -> std::io::Result<()> {
    // Logged to standard output and kept for the panel's log tail; the
    // filter can be switched to debug from the panel.
    let log_ring = ops_view::LogRing::default();
    let client_errors = observe::ClientErrorRing::new(config.web.client_error_ring);
    let early_ends = observe::EarlyEnds::new(config.web.early_end_list);
    let ops_view = {
        use tracing_subscriber::prelude::*;
        let filter =
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
        let base = filter.to_string();
        let (filter, handle) = tracing_subscriber::reload::Layer::new(filter);
        tracing_subscriber::registry()
            .with(filter)
            .with(observe::ErrorLayer(client_errors.clone()))
            .with(
                tracing_subscriber::fmt::layer()
                    // Plain text: the writer is a pipe or a file under a service
                    // manager, and the admin log page shows the same bytes.
                    .with_ansi(false)
                    .with_writer(log_ring.clone()),
            )
            .init();
        let set_debug = std::sync::Arc::new(move |on: bool| {
            let wanted = if on {
                "debug".to_string()
            } else {
                base.clone()
            };
            handle
                .reload(tracing_subscriber::EnvFilter::new(wanted))
                .is_ok()
        });
        let view = ops_view::OpsView::new(log_ring, set_debug);
        view.store_settings
            .store(config.store_settings, std::sync::atomic::Ordering::Relaxed);
        view.compare_roster.store(
            config.access.compare_roster_hash,
            std::sync::atomic::Ordering::Relaxed,
        );
        view
    };
    log_panics();

    // Resolved before anything binds, so a misconfiguration is one error at
    // start-up rather than a listener that quietly did not come up.
    // Shared by the gate, which answers a client's player data, and the asset
    // service, which is where the client's platform id actually arrives.
    // Everyone searching for a quick match, shared across every listener: the
    // two players being paired arrive on different connections.
    let matchmaking = pes_era_keyvalue::matchmaking::MatchQueue::default();
    // Saved PES 2013 player profiles, shared the same way: kept by the menu
    // connection that receives them and rendered by the dispatcher's copy.
    let player_profiles = pes_era_keyvalue::player_profile::PlayerProfiles::default();
    // Every other record a player sets about itself and reads back (nicknames,
    // game plans, avatars, co-op filters, achievement bits), shared the same
    // way. See `pes_era_keyvalue::player_settings`.
    let player_settings = pes_era_keyvalue::player_settings::PlayerSettings::default();
    // Off unless the deployment asks. See `config::RelayProbeConfig`.
    let relay_probe = if config.relay_probe.enabled {
        let (host, bind) = config
            .relay_probe
            .resolve(&config.advertise_ip)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string()))?;
        let log = relay_probe::log_path(&config.database);
        tokio::spawn(async move {
            if let Err(e) = relay_probe::serve(bind, log).await {
                tracing::error!(error = %e, "relay probe did not bind");
            }
        });
        Some(pes_service_gate::assets::RelayProbe {
            host,
            port: config.relay_probe.port,
            applies: std::sync::Arc::new(pes_era_keyvalue::pes2021_coop::in_coop),
        })
    } else {
        None
    };

    // Off unless the deployment asks. See `config::GameRelayConfig`. The
    // selection: a PES 2021 player in a co-op group or room, or with
    // `quick_match` any paired player, whose pairing has been rendered and so
    // has a match; everyone else falls through to the probe or to P2P. A PES
    // 2017 player in a Team Play room is given the room's port over TCP
    // (`pes_era_keyvalue::pes2021_menu::TeamPlayRelay`), on the same relay.
    let live_feed = live_centre::LiveFeed::new();
    let team_names = myclub::team_names(&config.myclub)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    let mut team_play_relay = pes_era_keyvalue::pes2021_menu::TeamPlayRelay::default();
    let mut match_relay = pes_era_keyvalue::pes2021_menu::MatchRelay::default();
    let game_relay = if config.game_relay.enabled {
        let (host, bind) = config
            .game_relay
            .resolve(&config.advertise_ip)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string()))?;
        let mode = match config
            .game_relay
            .relay_mode()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string()))?
        {
            config::GameRelayMode::Forward => game_relay::Mode::Forward,
            config::GameRelayMode::Terminate => {
                game_relay::Mode::Terminate(game_relay::hub::Settings {
                    member_list_stream: config.game_relay.member_list_stream,
                    link_idle: std::time::Duration::from_secs(config.game_relay.link_idle_secs),
                    half_open_idle: std::time::Duration::from_secs(
                        config.game_relay.half_open_secs,
                    ),
                    links_per_ip: config.game_relay.links_per_ip,
                    link_rate: config.game_relay.link_rate,
                    stray_rate: config.game_relay.stray_rate,
                    ..Default::default()
                })
            }
        };
        let relay = game_relay::GameRelay::new(
            bind,
            config.game_relay.port_first,
            config.game_relay.port_last,
            std::time::Duration::from_secs(config.game_relay.idle_secs),
            mode,
        );
        let quick_match = config.game_relay.quick_match;
        {
            // **Seam.** The game relay keeps no counters a status page can
            // read, so its line shows the configuration only.
            let line = (
                format!(
                    "Game relay, ports {}-{}",
                    config.game_relay.port_first, config.game_relay.port_last
                ),
                format!(
                    "on, {:?} mode (load not exposed)",
                    config.game_relay.relay_mode().ok()
                ),
            );
            live_feed.add_relay_probe(std::sync::Arc::new(move || vec![line.clone()]));
            // The listeners bind before this runs and a failed bind stops the
            // start, so a registered game relay is up.
            live_feed.add_endpoint("relay", "Game relay", std::sync::Arc::new(|| true));
        }
        if let Some(n) = std::env::var("PES21_PHANTOMS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|n| *n > 0)
        {
            relay.set_phantoms(n);
        }
        {
            let (relay, host) = (relay.clone(), host.clone());
            team_play_relay = pes_era_keyvalue::pes2021_menu::TeamPlayRelay::new(
                std::sync::Arc::new(move |key, pid| match relay.endpoint_for(key, Some(pid)) {
                    Ok(port) => {
                        tracing::info!(pid, key, port, "team play room given its game relay");
                        Some((host.clone(), port))
                    }
                    Err(e) => {
                        tracing::error!(pid, key, error = %e, "game relay port not bound");
                        None
                    }
                }),
            );
        }
        tracing::info!(
            %host, %bind, first = config.game_relay.port_first, last = config.game_relay.port_last, quick_match,
            ?mode, "game relay on",
        );
        let endpoint: std::sync::Arc<dyn Fn(i64) -> Option<u16> + Send + Sync> =
            std::sync::Arc::new(move |pid| {
                // A Team Play lobby room's match is keyed by the room, as for
                // PES 2017, since the World holds no match for it.
                let room_key = pes_era_keyvalue::pes2021_rooms::lobby_room_of_player(pid)
                    .map(pes_era_keyvalue::pes2021_menu::TeamPlayRelay::match_key);
                if room_key.is_none()
                    && !quick_match
                    && !pes_era_keyvalue::pes2021_coop::in_coop(pid)
                {
                    return None;
                }
                let Some(key) =
                    room_key.or_else(|| pes_era_keyvalue::pes2021_world::match_of_player(pid))
                else {
                    tracing::warn!(pid, "game relay asked for by a player with no match");
                    return None;
                };
                match relay.endpoint_for(key, Some(pid)) {
                    Ok(port) => Some(port),
                    Err(e) => {
                        tracing::error!(pid, key, error = %e, "game relay port not bound");
                        None
                    }
                }
            });
        // PES 2020 asks for its relay over the gate, so the same selection
        // (quick match, co-op, Team Play) is offered to its handler.
        {
            let (endpoint, host) = (endpoint.clone(), host.clone());
            match_relay =
                pes_era_keyvalue::pes2021_menu::MatchRelay::new(std::sync::Arc::new(move |pid| {
                    endpoint(pid).map(|port| (host.clone(), port))
                }));
        }
        Some(pes_service_gate::assets::GameRelay { host, endpoint })
    } else {
        None
    };

    // Off unless the deployment asks. See `config::TurnConfig`.
    let turn = if config.turn.enabled {
        let (host, bind) = config
            .turn
            .resolve(&config.advertise_ip)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string()))?;
        let advertise_ip: std::net::IpAddr = host.parse().map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("turn host {host:?} is not an IP address"),
            )
        })?;
        let secret: Vec<u8> = if config.turn.secret.is_empty() {
            let mut random = [0u8; 32];
            getrandom::fill(&mut random).map_err(|e| std::io::Error::other(e.to_string()))?;
            random.to_vec()
        } else {
            config.turn.secret.clone().into_bytes()
        };
        let files = if config.turn.tls_cert.trim().is_empty() {
            None
        } else {
            Some((
                std::path::Path::new(config.turn.tls_cert.trim()),
                std::path::Path::new(config.turn.tls_key.trim()),
            ))
        };
        let tls_bind = std::net::SocketAddr::new(bind.ip(), config.turn.tls_port());
        let identity = pes_turn::tls::identity(files, advertise_ip)?;
        let tls_config = pes_turn::tls::tls_config(&identity)?;
        let (dtls_cert, dtls_key) = pes_turn::tls::dtls_certificate(&identity, advertise_ip)?;
        if files.is_some() && dtls_key == pes_turn::tls::DtlsKey::Generated {
            tracing::warn!(
                key = %config.turn.tls_key.trim(),
                "turn.tls_key is not ECDSA P-256 or P-384, which is all the DTLS library signs with; \
                 DTLS presents a generated self-signed ECDSA certificate instead"
            );
        }
        if config.turn.tls_port() != config.turn.port {
            // The client allocates again, over DTLS on UDP, at the port named
            // in the TLS reply's SOFTWARE, which is the TLS port.
            tracing::warn!(
                port = config.turn.port,
                tls_port = config.turn.tls_port(),
                "turn.tls_port differs from turn.port; PES 2021's DTLS allocation goes to UDP tls_port, where nothing listens"
            );
        }
        let server = pes_turn::TurnServer::bind(pes_turn::Config {
            bind,
            advertise_ip,
            relay_ports: (config.turn.relay_port_first, config.turn.relay_port_last),
            realm: config.turn.realm.clone(),
            secret: secret.clone(),
            max_lifetime: 600,
            max_allocations: config.turn.max_allocations,
            tls: Some(pes_turn::TlsListen {
                bind: tls_bind,
                config: tls_config,
            }),
            dtls: Some(dtls_cert),
        })
        .await?;
        tracing::info!(%bind, %tls_bind, %host, self_signed = files.is_none(), "turn server listening");
        live_feed.add_endpoint("turn", "TURN", std::sync::Arc::new(|| true));
        tokio::spawn(server.run());
        let ttl = config.turn.credential_ttl_secs;
        Some(pes_service_gate::assets::TurnList {
            host,
            port: config.turn.port,
            tls_port: config.turn.tls_port(),
            credentials: std::sync::Arc::new(move |pid| {
                let c = pes_turn::credentials(&secret, pid, pes_turn::now_secs(), ttl);
                (c.id, c.pw)
            }),
        })
    } else {
        None
    };

    // PES 2020 asks for its TURN list over the gate, so the same server and
    // logins the HTTP route names are offered to its handler.
    let turn_offer = match &turn {
        Some(t) => {
            let t = t.clone();
            pes_era_keyvalue::pes2021_menu::TurnOffer::new(std::sync::Arc::new(move |pid| {
                let (id, pw) = (t.credentials)(pid);
                tracing::info!(pid, host = %t.host, port = t.port, tls_port = t.tls_port, "turn server list issued over the gate");
                pes_era_keyvalue::pes2021_menu::TurnGrant {
                    host: t.host.clone(),
                    port: t.port,
                    tls_port: t.tls_port,
                    id,
                    pw,
                }
            }))
        }
        None => pes_era_keyvalue::pes2021_menu::TurnOffer::default(),
    };

    // Named file or memory. A deployment that leaves this empty is told, once,
    // because "my players have to create an account every restart" is
    // otherwise a mystery rather than a setting.
    let accounts = if config.accounts_file.trim().is_empty() {
        tracing::warn!("accounts_file is empty; accounts are kept in memory and lost on restart");
        pes_era_keyvalue::account::AccountStore::default()
    } else {
        let store = pes_era_keyvalue::account::AccountStore::with_file(&config.accounts_file);
        tracing::info!(path = %config.accounts_file, players = store.len(), "accounts loaded");
        store
    };
    // Checked with the rest of this deployment's choices, at start-up rather
    // than at the first login that would otherwise expose the typo.
    let auth_mode = config
        .auth_mode()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string()))?;
    let steam_auth_mode = config
        .steam_auth_mode()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string()))?;
    let steam_verify_mode = config
        .steam_verify_mode()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string()))?;
    // Checked against the client's own spellings now, so a typo in a
    // competition stops the server rather than showing a player the wrong one.
    let schedule_set = web_schedule::ScheduleConfig::resolve(
        &config,
        stored_schedule(&config.database).as_deref(),
    );
    let (built, cups) = schedule_set
        .build()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    let schedule = pes_era_keyvalue::competitions::SharedSchedule::new(built);
    if !cups.is_empty() {
        tracing::info!(competitions = cups.len(), "online competitions defined");
    }
    pes_era_keyvalue::pes2013_compe::configure(cups);
    let live = schedule.current();
    if !(live.events.is_empty() && live.leagues.is_empty() && live.matchdays.is_empty()) {
        tracing::info!(
            events = live.events.len(),
            efootball_league = live.leagues.len(),
            matchdays = live.matchdays.len(),
            "competitions scheduled",
        );
    }
    // Built once, before anything binds: a database that does not load or a
    // catalogue that does not check stops the start with the path or the entry
    // named, rather than leaving players with a myClub that answers nothing.
    let myclub = myclub::economy(&config.myclub)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    let myclub_cards = myclub::cards(&config.myclub)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    pes2013_data::load(&config.pes2013)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    pes2011_data::load(&config.pes2011)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    pes2012_data::load(&config.pes2012)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    pes2014_data::load(&config.pes2014);
    // The account table. Shares `config.database` with the World's own
    // projection rather than naming a file of its own: an account is one row
    // whether a title's own login provisioned it or a player registered it
    // through the web panel, and giving the two files their own migration
    // stories to keep in step would be a second thing to get wrong for no
    // benefit. Empty keeps accounts in memory, the same tolerance every other
    // persisted store here already has, and for the same reason: a deployment
    // that has not configured a database should still serve, not refuse to
    // start.
    let identity_db: std::sync::Arc<std::sync::Mutex<pes_storage_sqlite::SqliteIdentity>> = {
        let opened = if config.database.trim().is_empty() {
            pes_storage_sqlite::SqliteIdentity::in_memory()
        } else {
            pes_storage_sqlite::SqliteIdentity::open(&config.database)
        };
        match opened {
            Ok(db) => std::sync::Arc::new(std::sync::Mutex::new(db)),
            Err(e) => {
                tracing::error!(
                    %e,
                    database = %config.database,
                    "cannot open the account table; accounts are kept in memory for this run",
                );
                std::sync::Arc::new(std::sync::Mutex::new(
                    pes_storage_sqlite::SqliteIdentity::in_memory()
                        .expect("an in-memory database always opens"),
                ))
            }
        }
    };
    // What every title's login checks a credential against. One gate, shared,
    // because `AuthMode` and the account table it reads are deployment-wide
    // choices, not per-title ones.
    let login_gate = pes_identity::LoginGate::new(identity_db.clone(), auth_mode);
    // The same table under PES 2017 and PES 2021's own mode, so
    // `auth.steam_login = "linked"` tightens those two titles and no other.
    let steam_gate = pes_identity::LoginGate::new(identity_db.clone(), steam_auth_mode)
        .with_bound(config.steam_login_bound());
    // One nonce record for every gate listener, so a ticket cannot be replayed
    // by switching to another port.
    let nonsteam_tickets =
        pes_identity::nonsteam::TicketChecker::new(config.auth.nonsteam_window_secs);
    // What PES 2010-2013's TCP login is checked against: the Konami ID check
    // over HTTP records here, the account and menu services read it back.
    let konami_logins = pes_era_keyvalue::konami_login::KonamiLogins::for_mode(auth_mode);
    tracing::info!(
        mode = auth_mode.as_str(),
        steam_mode = steam_auth_mode.as_str(),
        "identity backend up",
    );

    // What the Announcements admin page edits: the EULA/terms notice, the
    // 2010-2013 lobby greeting and the news list. Shares `config.database`
    // for the same reason the account table does. Opened once, here, so
    // every gate/news/asset service built below and the web panel built at
    // the end both read the same live feeds - an edit through the panel
    // reaches every one of them without a restart.
    let announcements = {
        let opened = if config.database.trim().is_empty() {
            pes_storage_sqlite::SqliteAnnouncements::in_memory()
        } else {
            pes_storage_sqlite::SqliteAnnouncements::open(&config.database)
        };
        let db = match opened {
            Ok(db) => db,
            Err(e) => {
                tracing::error!(
                    %e,
                    database = %config.database,
                    "cannot open the announcements table; announcements are kept in memory for this run",
                );
                pes_storage_sqlite::SqliteAnnouncements::in_memory()
                    .expect("an in-memory database always opens")
            }
        };
        web_content::AnnouncementsAdmin::open(std::sync::Arc::new(std::sync::Mutex::new(db)))
            .expect("a freshly opened database loads")
    };

    let listeners = config
        .listeners()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string()))?;
    let workers = config.workers;
    let advertise = config.advertise_ip.clone();
    let sign = config.sign_outbound;
    let net = Net::from_config(&config)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string()))?;
    tracing::info!(bind = %net.bind, "binding every listener on this address");
    // One set for every asset listener, so a client cannot multiply its
    // allowance by spreading attempts across a title's own port and the
    // shared one.
    let account_creation =
        pes_service_gate::limit::AccountCreation::new(config.auth.max_new_accounts_per_hour);
    let konami_limits = pes_service_gate::assets::KonamiIdLimits {
        creation: account_creation.clone(),
        ..Default::default()
    };

    // A role a title expects that no listener covers. `listeners` skips a role
    // with no configured port and no built-in default, which is every role but
    // the gate for the key-value titles, and skipping it silently would leave an
    // operator waiting for a service that was never going to appear.
    for entry in &config.titles {
        let Some(title) = Title::from_str(&entry.title) else {
            continue;
        };
        let missing: Vec<&str> = title
            .spec()
            .roles
            .iter()
            .filter(|role| {
                !listeners
                    .iter()
                    .any(|l| l.title == title && l.role == **role)
            })
            .map(|role| role.as_str())
            .collect();
        if !missing.is_empty() {
            // One line per title, at info: a title served through a shared gate
            // (PES 2015 to PES 2021) legitimately has no port for most roles.
            tracing::info!(
                %title,
                roles = missing.join(", "),
                "roles with no port of their own; set one under [[titles]].ports to serve it",
            );
        }
    }

    // The first fixed-binary port for a role, whatever title owns it. Used only
    // for the defaults below, which exist so a deployment with no configuration
    // at all still serves PES6 on its documented ports.
    // What each configured title is actually known to be. `Support` was declared
    // and read by nothing, so a deployment could serve a title whose framing is a
    // guess and learn that only from a client that would not connect.
    for entry in &config.titles {
        let Some(title) = Title::from_str(&entry.title) else {
            continue;
        };
        if let Some(caveat) = title.caveat() {
            if title.spec().support.is_confirmed() {
                tracing::info!(%title, support = ?title.spec().support, "{caveat}");
            } else {
                tracing::warn!(%title, support = ?title.spec().support, "{caveat}");
            }
        }
    }
    // The key-value titles keep what their players create and set in the
    // database, so without one every restart loses it. Said once, by name,
    // because the symptom is a player whose profile is gone, a long way from
    // the setting that caused it.
    if config.database.trim().is_empty() {
        for title in listeners
            .iter()
            .filter(|l| l.title.era() == pes_proto::Era::KeyValue)
            .map(|l| l.title)
            .collect::<std::collections::BTreeSet<_>>()
        {
            tracing::warn!(
                %title,
                "database is empty; players, friends, communities and saved settings \
                 are kept in memory and lost on restart",
            );
        }
    }

    let port_of = |role: pes_proto::ServiceRole| -> Option<u16> {
        listeners
            .iter()
            .find(|l| l.role == role && l.title.era() == pes_proto::Era::FixedBinary && !l.own)
            .map(|l| l.port)
    };
    let title_config = config.titles.iter().find(|t| {
        Title::from_str(&t.title).is_some_and(|x| x.era() == pes_proto::Era::FixedBinary)
    });
    let served_title = title_config
        .and_then(|t| Title::from_str(&t.title))
        .unwrap_or(Title::Pes6);
    // The lobby byte of `0x4202` counts from zero within the title's own list;
    // see `Pes6Profile::with_lobby_offset`. WE2007 reaches PES6's lobbies
    // through PES6's lobby port, so it takes PES6's offset unless it has
    // lobbies of its own.
    let fixed_lobbies = all_lobbies(&config);
    let pes6_lobby_offset = lobby_offset(&fixed_lobbies, Title::Pes6);
    let we2007_lobby_offset = if fixed_lobbies.iter().any(|l| l.title == Title::We2007) {
        lobby_offset(&fixed_lobbies, Title::We2007)
    } else {
        pes6_lobby_offset
    };
    let observed_address = config.relay.observed_address;
    // A PES6 Competition is served by PES6's own lobby service.
    let pes6_lobby_port = listeners
        .iter()
        .find(|l| l.title == Title::Pes6 && l.role == pes_proto::ServiceRole::Lobby && !l.own)
        .map(|l| l.port)
        .unwrap_or(ports::MAIN_SERVICE);
    let pes6_cups_set = web_pes6_cups::Pes6CupsConfig::resolve(
        &config,
        stored_setting(&config.database, web_pes6_cups::SETTING_KEY).as_deref(),
    );
    let pes6_cups = pes_era_fixedbinary::pes6_compe::SharedCups::new(
        pes6_cups_set
            .build()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?,
    );
    let pes6_match_minutes = config.pes6_competition.match_minutes;
    let pes6_cup_minutes = config.pes6_competition.cups();
    let pes6 = {
        let pes6_cups = pes6_cups.clone();
        let advertise = advertise.clone();
        let login_gate = login_gate.clone();
        let access = net.access.clone();
        move |peer: SocketAddr| {
            let p = Pes6Profile::new()
                .with_login_gate(login_gate.clone())
                .with_access(access.clone())
                .with_source(peer.ip())
                .with_observed_address(observed_address)
                .with_lobby_offset(pes6_lobby_offset)
                .with_competition_server(&advertise, pes6_lobby_port)
                .with_competition_cups(pes6_cups.clone())
                .with_competition_match_minutes(pes6_match_minutes, pes6_cup_minutes.clone());
            if sign {
                p
            } else {
                p.unsigned()
            }
        }
    };
    let we2007 = {
        let login_gate = login_gate.clone();
        let access = net.access.clone();
        move |peer: SocketAddr| {
            let p = Pes6Profile::we2007()
                .with_login_gate(login_gate.clone())
                .with_access(access.clone())
                .with_source(peer.ip())
                .with_observed_address(observed_address)
                .with_lobby_offset(we2007_lobby_offset);
            if sign {
                p
            } else {
                p.unsigned()
            }
        }
    };

    // The lobby services, sharing one World.
    //
    // One World for every title, partitioned inside it rather than split into
    // several: a lobby belongs to a title, a session's title comes from the
    // listener it arrived on, and the World filters and refuses on that at every
    // point it could leak. Accounts are deliberately not partitioned, which is
    // what lets one player have one account across the games this serves.
    //
    // Where the World's events go comes first: `durability::start` replays the
    // event log into the database before it returns, so what is read back
    // below includes everything the last process logged. Read in the other
    // order, a log ahead of the database leaves the World handing out ids the
    // log already holds. See `crate::durability`.
    let persistence = config
        .event_log_path()
        .and_then(|log| durability::start(&config.database, &log));
    let lobby_configs = all_lobbies(&config);
    let pes2009_lobby_offset = lobby_offset(&lobby_configs, Title::Pes2009);
    let pes2008_lobby_offset = lobby_offset(&lobby_configs, Title::Pes2008);
    let pes5_lobby_offsets: std::collections::BTreeMap<Title, u16> =
        [Title::Pes5, Title::We9, Title::We9Le]
            .into_iter()
            .map(|t| (t, lobby_offset(&lobby_configs, t)))
            .collect();
    let mut world = World::new(lobby_configs);
    for (lobby, flags) in all_lobby_flags(&config) {
        world.set_lobby_flags(lobby, flags);
    }
    // Validated with the listeners, so this is a rule that can run.
    world.records_mut().set_division_rules(config.divisions);
    if config.divisions.strength_step > 0 {
        let strengths = myclub::team_strengths(&config.myclub)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
        if !strengths.is_empty() {
            let (lo, hi) = strengths
                .values()
                .fold((u32::MAX, 0), |(lo, hi), s| (lo.min(*s), hi.max(*s)));
            tracing::info!(
                teams = strengths.len(),
                weakest = lo,
                strongest = hi,
                "team strengths read for the divisions bonus"
            );
        }
        if strengths.is_empty() {
            tracing::warn!(
                "[divisions] strength_step is set but no team strengths were read; \
                 set [myclub] game_dir. No strength bonus will be awarded."
            );
        }
        pes_world::standings::set_team_strengths(strengths);
    }
    world.set_disconnect_policy(config.disconnects);
    world.set_ranking_rules(config.ranking);
    pes_world::records::set_ladder_teams(config.ladder.categories());
    world.set_room_rules(config.rooms);
    world.set_texts({
        let mut texts = config.messages.clone();
        texts.default_comment = texts
            .default_comment
            .replace("{server}", &config.server_name);
        texts
    });
    net.access
        .set_maintenance_text(&config.messages.maintenance);
    world.set_roster_comparison(config.access.compare_roster_hash);
    world.set_replace_duplicate_login(config.access.replace_duplicate_login);
    world.set_competition_entrant_expiry(config.cups.entrant_expiry_secs());
    if let Some(secs) = config.access.repair_after_secs {
        world.set_repair_after_secs(secs);
    }
    world.set_language_comparison(config.access.compare_game_language);

    // Check test aids against public bind. Test aids must never run on a public
    // deployment, even if they could work. The only exception is when explicitly
    // allowed by [server] allow_test_aids = true, which should only be set on
    // developer machines.
    let active_aids = config.active_test_aids();
    if !active_aids.is_empty() {
        let is_public = config.advertise_ip_is_public();
        if is_public && !config.server.allow_test_aids {
            let aids_list = active_aids.join(", ");
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "test aids active ({}) cannot run on public bind (advertise_ip={:?}); \
                     set [server] allow_test_aids = true only on developer machines",
                    aids_list, config.advertise_ip
                ),
            ));
        }

        // Either test aids are not on a public bind, or allow_test_aids is explicitly set.
        // Log which ones are active.
        for aid in &active_aids {
            tracing::warn!(aid, "test aid active; for development only");
        }
    }

    if config.pes2013.phantom_session_members {
        world.set_phantom_session_members(true);
    }
    if let Some(n) = std::env::var("PES21_PHANTOMS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| *n > 0)
    {
        world.set_phantom_room_seats(n.min(21));
    }
    world.set_checksum_comparison(config.access.compare_checksum_before_match);
    world.set_version_comparison(config.access.compare_version_before_match);
    world.set_relay_auto_by_nat_type(config.relay.auto_by_nat_type);
    world.set_chat_filter(
        config.chat.banned_words.clone(),
        config.chat.warning.clone(),
    );
    world.set_hide_stats(!config.show_stats);
    world.set_relay_empty_chat(config.chat.relay_empty_lines);
    world.set_swallow_commands(config.chat.swallow_commands);
    world.set_group_search_min_chars(config.limits.group_search_min_chars);
    world.set_store_settings(config.store_settings);
    // PES 2017 and PES 2021 players are held by the accounts store, not by
    // any stored profile, and a player the World's directory does not hold is
    // missing from every list that shows someone offline, a clan's restored
    // requests among them. Ahead of the stored state, so a stored profile
    // wins where the two name one account.
    world.restore_directory(pes_era_keyvalue::pes2021_world::directory(&accounts));
    // Seeded from what earlier processes stored, before any connection: without
    // it every restart hands out profile ids from 1 again, and two accounts end
    // up with the same player id (observed: two PES 2013 accounts both given
    // profile 1, the second created after a restart). The same goes for friends,
    // communities, match ids and what players saved.
    if config.event_log_path().is_some() {
        let stored = durability::stored(&config.database);
        stored.seed_world(&mut world);
        // Lobby lists and the server's name as the panel last left them.
        if let Ok(db) = pes_storage_sqlite::SqliteStorage::open(&config.database) {
            for (title, lobbies) in db.saved_lobbies().unwrap_or_default() {
                if let Some(title) = Title::from_str(&title) {
                    world.apply(pes_world::Command::AdminEditLobbies { title, lobbies });
                }
            }
            if let Ok(Some(name)) = db.setting("server_name") {
                net.access.set_server_name(&name);
            }
            // PES 2021's auction house, as the last request left it; rounds
            // that ended while the server was down close on the next request.
            if let (Some(econ), Ok(Some(house))) = (
                &myclub,
                db.setting(pes_era_keyvalue::pes2021_myclub_auctions::SETTING_KEY),
            ) {
                econ.restore_auctions(&house);
            }
            // The runtime changes an admin made to agents and store products.
            if let (Some(econ), Ok(Some(stored))) = (
                &myclub,
                db.setting(pes_era_keyvalue::pes2021_myclub_tuning::SETTING_KEY),
            ) {
                if let Err(e) = econ.restore_tuning(&stored) {
                    tracing::warn!(error = %e, "the stored myClub tuning does not fit the catalogue; using the configured values");
                }
            }
            // The same for the PES 2015 to PES 2020 card agents.
            if let Ok(Some(stored)) =
                db.setting(pes_era_keyvalue::pes2017_myclub_tuning::SETTING_KEY)
            {
                web_myclub::restore_card_agents(&myclub_cards, &stored);
            }
        }
        // PES 2013's community boards rank every community storage holds,
        // not only those a player has described since the start.
        pes_era_keyvalue::pes2013_commu_stats::observe_groups(
            &world.group_records_of_title(Title::Pes2013.as_str()),
        );
        stored.seed_key_value(&matchmaking, &player_profiles);
        stored.seed_player_settings(&player_settings);
        stored.seed_mutes(
            &mut world,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0),
        );
        tracing::info!(
            profiles = stored.profiles.len(),
            friendships = stored.friends.len(),
            blocks = stored.blocks.len(),
            groups = stored.groups.len(),
            player_records = stored.profile_data.len(),
            last_match = stored.max_match_id,
            "stored state restored",
        );
    }
    // Players online per title, published by the game World after every
    // turn for the gates' server lists.
    let online_counts: std::collections::HashMap<
        Title,
        std::sync::Arc<std::sync::atomic::AtomicU32>,
    > = Title::ALL
        .iter()
        .map(|t| {
            (
                *t,
                std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0)),
            )
        })
        .collect();
    let online_count = {
        let counts = online_counts.clone();
        move |title: Title| counts.get(&title).cloned().unwrap_or_default()
    };
    // Who is online, for the web panel's operator view: refreshed at most
    // once a second, since a busy World turns far more often than anyone
    // reads it.
    let online_board: web::OnlineBoard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    client_errors.set_players(online_board.clone());
    let shutdown_schedule = ops::ShutdownSchedule::default();
    let room_board: web::RoomBoard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let lobby_board: web::LobbyBoard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let group_board: web::GroupBoardShared =
        std::sync::Arc::new(std::sync::Mutex::new(Default::default()));
    let public_board: web_public::PublicBoard =
        std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    // `/healthz`, `/readyz` and `/metrics`. Built here, before anything binds,
    // so `mark_ready` at the very end of start-up and `mark_unhealthy` from
    // the shutdown select below both have it in scope.
    let ops_status = metrics::Status::new(
        online_counts.iter().map(|(&t, c)| (t, c.clone())).collect(),
        net.limits.clone(),
        config.event_log_path(),
    );
    // No real connection yet: this instance is only the dispatch table's
    // registered profile, rebuilt per connection with its own peer address
    // by `serve_with_peer` below.
    let (lobby_rt, lobby) = Runtime::new(
        world,
        pes6(SocketAddr::from(([0, 0, 0, 0], 0))),
        QUEUE_DEPTH,
    );
    // What PES 2012's top menu says about competitions, which only the World
    // knows: kept current by the observer below, read by the HTTP side.
    let competition_panels = pes_era_keyvalue::pes2013_division::SharedPanels::default();
    let mut lobby_rt = lobby_rt.with_observer({
        let panels = competition_panels.clone();
        let mut panels_primed = false;
        let board = online_board.clone();
        let rooms = room_board.clone();
        let lobbies = lobby_board.clone();
        let groups = group_board.clone();
        let public = config.web.public_stats.then(|| public_board.clone());
        let feed = config.web.public_stats.then(|| live_feed.clone());
        let teams = team_names.clone();
        let searching = matchmaking.clone();
        let access = net.access.clone();
        let refuse_duplicate = access.refuse_duplicate_login;
        let mut refreshed = std::time::Instant::now() - std::time::Duration::from_secs(2);
        let game_counters = ops_status.game_counters();
        let early_ends = early_ends.clone();
        let client_errors = client_errors.clone();
        let schedule = shutdown_schedule.clone();
        let moderate = config
            .moderation
            .enabled
            .then(|| (identity_db.clone(), lobby.clone()));
        Box::new(move |world: &World, events: &[pes_world::Event]| {
            // The competition panels change when a competition does, and
            // once at the start.
            if !panels_primed
                || events
                    .iter()
                    .any(|e| matches!(e, pes_world::Event::CompetitionSaved { .. }))
            {
                panels_primed = true;
                let previous = panels.get();
                // Only PES 2012's own competitions: each title has its own
                // copy of a cup, and another title's winner or entrants
                // are not this menu's.
                let own = |r: &&pes_world::competition::CompetitionRecord| {
                    r.title() == Some(Title::Pes2012)
                };
                let finished: Vec<_> = world
                    .finished_competitions()
                    .iter()
                    .filter(own)
                    .cloned()
                    .collect();
                let running: Vec<_> = world.competitions().iter().filter(own).cloned().collect();
                let next = pes_era_keyvalue::pes2013_division::CompetitionPanels::from_world(
                    &finished,
                    &running,
                    |_| true,
                    &previous,
                    ops::unix_now(),
                );
                if next != previous {
                    panels.set(next);
                }
            }
            // A banned word bans its sender (`[moderation]`).
            if let Some((identity, rt)) = &moderate {
                for e in events {
                    if let pes_world::Event::BannedWordUsed { account, line } = e {
                        let banned = moderation::banned_word(
                            &mut identity.lock().expect("no panic holds this lock"),
                            *account,
                            line,
                            ops::unix_now(),
                        );
                        match banned {
                            Ok(days) => {
                                tracing::info!(
                                    account = account.get(),
                                    days,
                                    "banned for a banned word"
                                );
                                rt.try_send(pes_runtime::RuntimeMsg::Command(
                                    pes_world::Command::AdminDisconnectAccount {
                                        account: *account,
                                    },
                                ));
                            }
                            Err(e) => tracing::warn!(error = %e, "could not ban for a banned word"),
                        }
                    }
                }
            }
            // An admin's `#shutdown HH:MM` in game, scheduled as the panel's.
            for e in events {
                if let pes_world::Event::ShutdownRequested { at } = e {
                    match ops::next_time_of_day(at, ops::unix_now()) {
                        Some(when) => {
                            schedule.set(Some(when));
                            tracing::info!(at = %at, "shutdown scheduled from the game");
                        }
                        None => tracing::info!(at = %at, "ignored a #shutdown that is not HH:MM"),
                    }
                }
            }
            let now = world.online_by_title();
            for (title, count) in &online_counts {
                count.store(
                    now.get(title).copied().unwrap_or(0),
                    std::sync::atomic::Ordering::Relaxed,
                );
            }
            // Every turn, when a rule reads it: a second login a moment after
            // the first must be seen.
            // The cap can be turned on from the panel at run time, so it is
            // read here rather than once at start.
            if refuse_duplicate || access.max_users() > 0 {
                access.publish_online(world.online_accounts());
            }
            if refreshed.elapsed() >= std::time::Duration::from_secs(1) {
                refreshed = std::time::Instant::now();
                *board.lock().expect("no panic holds this lock") = world.online_players();
                *rooms.lock().expect("no panic holds this lock") = world.room_board();
                *lobbies.lock().expect("no panic holds this lock") = world.lobby_board();
                *groups.lock().expect("no panic holds this lock") = world.group_board();
                if let Some(public) = &public {
                    let lobbies = world.public_board();
                    if let Some(feed) = &feed {
                        let at = ops::unix_now();
                        feed.observe_board(&lobbies, &teams, at);
                        feed.observe_queue(&searching.searching(), &world.online_players(), at);
                    }
                    *public.lock().expect("no panic holds this lock") = lobbies;
                }
            }
            // Empty on most turns; see `metrics::GameCounters`'s doc for why
            // this counts from the events here rather than from a field on
            // `World`.
            game_counters.observe(world, events);
            early_ends.observe(events);
            client_errors.observe_events(events);
            if let Some(feed) = &feed {
                if events.iter().any(|e| {
                    matches!(
                        e,
                        pes_world::Event::MatchStarted { .. }
                            | pes_world::Event::MatchCompleted { .. }
                            | pes_world::Event::MatchEndedEarly { .. }
                    )
                }) {
                    feed.note_players(&world.online_players());
                    feed.observe_events(events, &teams, ops::unix_now());
                }
            }
        })
    });
    // Cloned before the sink takes the original: the web panel's admin
    // actions (today, deleting a player's profile) go through the same
    // event pipeline a live turn does, so the log and the projection never
    // disagree about what happened.
    let web_events = persistence.as_ref().map(|p| p.events.clone());
    // Without this the World's events are dropped after every turn, which is
    // what happened for as long as nothing called `Runtime::take_events`.
    if let Some(persistence) = persistence {
        lobby_rt = lobby_rt.with_event_sink(persistence.events);
        // Not awaited. The runtime's task holds the sender until the process
        // shuts down; shutting down drops it, which ends the drain after its
        // last sync and flush, and dropping the tokio runtime waits for that
        // blocking task to return.
        drop(persistence.drained);
    }
    // Read back what that projection holds. A login reports the account's own
    // profiles from here; without it the only thing a login can report is a
    // profile invented from the login name, and a player created on an earlier
    // connection is missing from the list the client is about to use. See
    // `pes_era_keyvalue::bridge::ProfileStore`.
    let profile_store = config
        .event_log_path()
        .and_then(|_| durability::profile_store(&config.database));
    // What the HTTP ranking boards read: the same projection, so they rank
    // what the World has recorded. None without one, and the boards are empty.
    let standings = config.event_log_path().and_then(|_| {
        standings::StoredStandings::open(
            &config.database,
            player_settings.clone(),
            myclub.clone(),
            accounts.clone(),
        )
    });
    // The relay, if this deployment runs one. Attached to the lobby runtime and
    // nowhere else, because rooms live there and a room is what gets relayed.
    // A misconfiguration is fatal here rather than reported: an operator who
    // asked for a relay and got a silent direct introduction would find out from
    // the player it was meant to help.
    if config.relay.enabled {
        let (bind, advertise) = config
            .relay
            .resolve(&config.advertise_ip)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string()))?;
        let mut pes_relay_instance = pes_relay::Relay::new(
            bind,
            advertise,
            config.relay.port_first..=config.relay.port_last,
        );
        if config.relay.max_pairs != 0 {
            pes_relay_instance = pes_relay_instance.with_max_allocations(config.relay.max_pairs);
        }
        let pool = pes_relay::RelayPool::start(pes_relay_instance, config.relay.ready);
        {
            let watch = pool.watcher();
            let range = format!("{}-{}", config.relay.port_first, config.relay.port_last);
            live_feed.add_relay_probe(std::sync::Arc::new(move || {
                let (pool, live) = (watch.stats(), watch.live());
                vec![(
                    format!("UDP relay, ports {range}"),
                    format!(
                        "{} pairs live, {} handed out, {} times empty",
                        live.allocations_live, pool.taken, pool.exhausted
                    ),
                )]
            }));
        }
        live_feed.add_endpoint("relay", "UDP relay", std::sync::Arc::new(|| true));
        lobby_rt = lobby_rt
            .with_relay(Box::new(relay::PoolAllocator::new(pool)))
            .with_relay_release_on_match_end(config.relay.release_on_match_end);
        tracing::info!(
            %bind,
            %advertise,
            ports = format!("{}-{}", config.relay.port_first, config.relay.port_last),
            ready = config.relay.ready,
            "relay up; accounts still opt in individually",
        );
    }
    // PES4's pairing service, with a relay of its own. A port that does not
    // bind stops the start, like every other listener: a hook asking a port
    // nobody answers only ever logs "no answer".
    // The matches the panel's PES4 page holds, shared with the pairing service.
    let pes4_lobby = web_pes4::Pes4Lobby::default();
    if config.pes4.enabled {
        let (pairing, relay_bind, advertise) = config
            .pes4
            .resolve(&config.advertise_ip)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string()))?;
        let relay = pes_relay::Relay::new(
            relay_bind,
            advertise,
            config.pes4.relay_port_first..=config.pes4.relay_port_last,
        );
        let settings = pes_relay::rendezvous::Settings {
            expect_source: config.pes4.expect_source,
            ..Default::default()
        };
        let socket = tokio::net::UdpSocket::bind(pairing).await.map_err(|e| {
            std::io::Error::new(
                e.kind(),
                format!("pes4 pairing service on udp {pairing}: {e}"),
            )
        })?;
        // Registered mode pairs only a code the panel issued to a signed-in
        // player; open mode keeps pairing whatever two hooks share.
        let mut rendezvous = pes_relay::rendezvous::Rendezvous::new(relay, settings);
        if auth_mode == pes_identity::AuthMode::Registered {
            let lobby = pes4_lobby.clone();
            rendezvous = rendezvous.with_code_filter(std::sync::Arc::new(move |code| {
                lobby.has_code(code, std::time::Instant::now())
            }));
        }
        tokio::spawn(pes_relay::rendezvous::serve(socket, rendezvous));
        tracing::info!(
            %pairing,
            %advertise,
            relay_ports = format!("{}-{}", config.pes4.relay_port_first, config.pes4.relay_port_last),
            expect_source = config.pes4.expect_source,
            "pes4 pairing service listening",
        );
    }
    lobby_rt.add_profile(we2007(SocketAddr::from(([0, 0, 0, 0], 0))));
    // PES5, WE9 and WE9LE share a dispatch table with each other and not with
    // PES6: seven packet ids mean something different in the two dialects. So a
    // deployment serving both needs both profiles in the dispatcher, and a
    // connection renders through the one for the port it arrived on.
    //
    // Without this a configured PES5 deployment bound PES5's ports and answered
    // them with PES6 packets, since the listener setup below found a port for a
    // role without checking which title owned it. That is the same defect
    // `polyglot.rs` catches inside the dispatcher, reappearing in the code that
    // builds it.
    for title in listeners
        .iter()
        .filter(|l| l.title.era() == pes_proto::Era::FixedBinary)
        .map(|l| l.title)
        .filter(|t| {
            !matches!(
                t,
                Title::Pes6 | Title::We2007 | Title::Pes2008 | Title::Pes2009
            )
        })
        .collect::<std::collections::BTreeSet<_>>()
    {
        let p = Pes5Profile::for_title(title);
        lobby_rt.add_profile(if sign { p } else { p.unsigned() });
    }
    // PES 2009 has PES6's dispatch table and its own record sizes, so it is
    // neither of the two above.
    if listeners.iter().any(|l| l.title == Title::Pes2009) {
        // The World's messages render through this profile, not the
        // per-connection one, so it needs the lobby offset as well: an
        // invitation names its lobby by the client's index.
        let p = Pes2009Profile::new().with_lobby_offset(pes2009_lobby_offset);
        lobby_rt.add_profile(if sign { p } else { p.unsigned() });
    }
    // PES 2008 wraps PES 2009's profile, with records of its own.
    if listeners.iter().any(|l| l.title == Title::Pes2008) {
        let p = Pes2008Profile::new().with_lobby_offset(pes2008_lobby_offset);
        lobby_rt.add_profile(if sign { p } else { p.unsigned() });
    }
    // Every key-value title this deployment serves needs a profile in the same
    // dispatcher, or its connections render through whichever profile the runtime
    // was built with. That is the defect `polyglot.rs` exists to catch.
    for title in listeners
        .iter()
        .filter(|l| l.title.era() == pes_proto::Era::KeyValue)
        .map(|l| l.title)
        .collect::<std::collections::BTreeSet<_>>()
    {
        // The 2021 generation renders what the World sends it through its own
        // chain: the lobby chain below is the 2010-2013 generation's, and would
        // put a pairing on the wire in that generation's shape. Only rendering
        // happens through this copy, so the parts that answer requests are left
        // at their defaults; the account store and queue are the shared ones.
        if matches!(
            title,
            Title::Pes2021
                | Title::Pes2020
                | Title::Pes2017
                | Title::Pes2018
                | Title::Pes2019
                | Title::Pes2014
                | Title::Pes2015
                | Title::Pes2016
        ) {
            let p = pes_era_keyvalue::pes2021::profile(
                title,
                &pes_era_keyvalue::pes2021::Pes2021Config {
                    accounts: accounts.clone(),
                    queue: matchmaking.clone(),
                    cheat: config.integrity.apply(title, config.access.cheat_policy()),
                    // A pairing introduces each player with his myClub
                    // results, read from the economy's store at render time.
                    settings: player_settings.clone(),
                    myclub: myclub.clone(),
                    ..Default::default()
                },
            );
            lobby_rt.add_profile(if sign { p } else { p.unsigned() });
            continue;
        }
        let blocks = key_value_blocks(&config, title);
        lobby_rt.add_profile(LobbyProfile::menu_and_rooms_with_profiles(
            title,
            MenuHandler::default()
                .with_blocks(blocks)
                .with_match_queue(matchmaking.clone())
                .with_player_profiles(player_profiles.clone())
                // Renderers read what players saved (a home city's
                // community, team-rank votes, Master League records); with a
                // store of its own this copy found none of it, and PES 2013
                // asked for a home city at every login (observed).
                .with_player_settings(player_settings.clone())
                .with_konami_logins(konami_logins.clone())
                .with_cheat_policy(config.integrity.apply(title, config.access.cheat_policy())),
            profile_store.clone(),
        ));
    }
    // Every task that owns a World, watched by the end of `run`. Their state
    // is in memory only, so one that ends leaves every connection it served
    // talking to nothing; exiting lets a supervisor start a whole process.
    let mut worlds = WorldTasks::default();
    worlds.spawn("lobby", async move { lobby_rt.run().await });

    // A deployment that configured fixed-binary titles gets a listener per
    // configured role, each serving its own title's profile. One that configured
    // nothing at all gets PES6 on its documented ports, which is what this server
    // did before the configuration file existed.
    // The gate role is excluded: for this era it is the news service, which has
    // its own runtime and binds further down. Including it here bound PES6's
    // 10881 twice and the process died at start-up with a bare "address already
    // in use". Found by running the default configuration, which no test does.
    // Service ports that several titles dial are bound once, after every
    // title below has registered its profile for them.
    let mut shares = ServiceShares::new(config.shared_services(&listeners));
    let configured: Vec<config::Listener> = listeners
        .iter()
        .filter(|l| l.title.era() == pes_proto::Era::FixedBinary)
        .filter(|l| l.role != pes_proto::ServiceRole::Gate)
        .cloned()
        .collect();
    // Resolved whether or not anything is configured, because the news service
    // advertises them to clients and has to name real ports.
    let lobby_port = port_of(pes_proto::ServiceRole::Lobby).unwrap_or(ports::MAIN_SERVICE);
    let menu_port = port_of(pes_proto::ServiceRole::Menu).unwrap_or(ports::NETWORK_MENU);
    let account_port = port_of(pes_proto::ServiceRole::Account).unwrap_or(ports::LOGIN_PES6);
    // The fallback is for an empty configuration, not for one that named only
    // key-value titles. An earlier version tested `configured.is_empty()` alone,
    // so a PES 2021 deployment bound its own four ports and PES6's four as well,
    // and announced itself as serving PES6. Found by running that configuration
    // and reading the log.
    if listeners.is_empty() {
        serve_with_peer(&net, lobby_port, lobby.clone(), pes6.clone()).await?;
        serve_with_peer(&net, menu_port, lobby.clone(), pes6.clone()).await?;
        serve_with_peer(&net, account_port, lobby.clone(), pes6).await?;
        // WE2007 shares every layout with PES6 and is told apart by its login
        // port.
        serve_with_peer(&net, ports::LOGIN_WE2007, lobby.clone(), we2007).await?;
    } else {
        for listener in &configured {
            let title = listener.title;
            // The two dialects are different types, so the branch is here rather
            // than inside one closure. `serve` stamps each connection with
            // `profile.variant()`, so the dispatcher renders through the profile
            // for the port the client arrived on and nothing is inferred from the
            // traffic.
            match title {
                Title::Pes6 => {
                    shares
                        .serve(&net, listener, lobby.clone(), pes6.clone())
                        .await?
                }
                Title::We2007 => {
                    shares
                        .serve(&net, listener, lobby.clone(), we2007.clone())
                        .await?
                }
                // Bound below, with their gates.
                Title::Pes2008 | Title::Pes2009 => {}
                _ => {
                    // Bound by value so the closure the listener keeps borrows
                    // nothing from this loop.
                    let login_gate = login_gate.clone();
                    let access = net.access.clone();
                    let offset = pes5_lobby_offsets.get(&title).copied().unwrap_or(0);
                    let five = move |peer: SocketAddr| {
                        let p = Pes5Profile::for_title(title)
                            .with_login_gate(login_gate.clone())
                            .with_access(access.clone())
                            .with_source(peer.ip())
                            .with_observed_address(observed_address)
                            .with_lobby_offset(offset);
                        if sign {
                            p
                        } else {
                            p.unsigned()
                        }
                    };
                    shares.serve(&net, listener, lobby.clone(), five).await?;
                }
            }
        }

        // WE2007 shares PES6's lobby and menu, on the same two ports, and is
        // told apart only by its login port. So it is not a separate set of
        // listeners: a deployment that serves PES6 serves it by also answering
        // 20203, and a deployment that names WE2007 explicitly gets a listener
        // for it from the loop above like any other title.
        //
        // Restored here. An earlier version served this port unconditionally,
        // and the rewrite that gave each configured listener its own profile
        // dropped it, so the default deployment stopped answering WE2007
        // clients. Nothing noticed until a test started the binary.
        let serves_pes6 = configured.iter().any(|l| l.title == Title::Pes6);
        let serves_we2007 = configured.iter().any(|l| l.title == Title::We2007);
        // A key-value title's chat port can be the same number (the shared
        // service layout gives PES 2010 to PES 2016 chat on 20203); binding it
        // twice stopped a PES6 plus PES 2013 deployment at start-up.
        let port_taken = listeners
            .iter()
            .any(|l| l.port == ports::LOGIN_WE2007 && l.title.era() != pes_proto::Era::FixedBinary);
        if serves_pes6 && !serves_we2007 && !port_taken && !config.disabled(Title::We2007) {
            serve_with_peer(&net, ports::LOGIN_WE2007, lobby.clone(), we2007).await?;
        }
    }

    // PES 2009: every port it has, the gate's included, answers every PES 2009
    // request. A recorded session does exactly that (observed), and the
    // server list its replay carries sends network-menu entries to the gate's
    // port, so a port that answered only the gate's requests would leave a
    // client that followed one of them unanswered. See
    // `Pes2009Profile::with_gate`.
    if listeners.iter().any(|l| l.title == Title::Pes2009) {
        let title = Title::Pes2009;
        let port_for = |role: pes_proto::ServiceRole| -> u16 {
            listeners
                .iter()
                .find(|l| l.title == title && l.role == role && !l.own)
                .map(|l| l.port)
                .or_else(|| config::default_port(title, role))
                .unwrap_or(0)
        };
        let news_config = NewsConfig::pes2009(
            &advertise,
            port_for(pes_proto::ServiceRole::Gate),
            port_for(pes_proto::ServiceRole::Account),
            port_for(pes_proto::ServiceRole::Lobby),
            port_for(pes_proto::ServiceRole::Menu),
        );
        let gate = std::sync::Arc::new(NewsProfile::with_feed(
            title,
            news_config,
            announcements.news.clone(),
            SystemClock,
        ));
        let hook: pes_era_fixedbinary::profile_pes2009::GateHook =
            std::sync::Arc::new(move |packet, out| gate.handle_directly(packet, out));
        let login_gate = login_gate.clone();
        let access = net.access.clone();
        let offset = pes2009_lobby_offset;
        let make = move |peer: SocketAddr| {
            let p = Pes2009Profile::new()
                .with_login_gate(login_gate.clone())
                .with_access(access.clone())
                .with_source(peer.ip())
                .with_lobby_offset(offset)
                .with_gate(hook.clone());
            if sign {
                p
            } else {
                p.unsigned()
            }
        };
        for listener in listeners.iter().filter(|l| l.title == title) {
            shares
                .serve(&net, listener, lobby.clone(), make.clone())
                .await?;
        }
        if !config.own_http_ports().iter().any(|h| h.title == title) {
            tracing::warn!(
                %title,
                "no web port; the client's auth.php login has nowhere to go. \
                 Set own_ports = {{ http = <port>, https = <port> }} and point \
                 pes2009web.winning-eleven.net at them",
            );
        }
    }

    // PES 2008: as PES 2009, every port answers every request, the gate's
    // included, since its server list is PES 2009's (see
    // `NewsConfig::pes2008`). It has no web service of its own: its one web
    // address is a page it opens in the system's browser (READ, 0xbb5810
    // passes it to ShellExecuteA when a server refuses the version).
    if listeners.iter().any(|l| l.title == Title::Pes2008) {
        let title = Title::Pes2008;
        let port_for = |role: pes_proto::ServiceRole| -> u16 {
            listeners
                .iter()
                .find(|l| l.title == title && l.role == role && !l.own)
                .map(|l| l.port)
                .or_else(|| config::default_port(title, role))
                .unwrap_or(0)
        };
        let news_config = NewsConfig::pes2008(
            &advertise,
            port_for(pes_proto::ServiceRole::Gate),
            port_for(pes_proto::ServiceRole::Account),
            port_for(pes_proto::ServiceRole::Lobby),
            port_for(pes_proto::ServiceRole::Menu),
        );
        let gate = std::sync::Arc::new(NewsProfile::with_feed(
            title,
            news_config,
            announcements.news.clone(),
            SystemClock,
        ));
        let hook: pes_era_fixedbinary::profile_pes2009::GateHook =
            std::sync::Arc::new(move |packet, out| gate.handle_directly(packet, out));
        let login_gate = login_gate.clone();
        let access = net.access.clone();
        let offset = pes2008_lobby_offset;
        let make = move |peer: SocketAddr| {
            let p = Pes2008Profile::new()
                .with_login_gate(login_gate.clone())
                .with_access(access.clone())
                .with_source(peer.ip())
                .with_lobby_offset(offset)
                .with_gate(hook.clone());
            if sign {
                p
            } else {
                p.unsigned()
            }
        };
        for listener in listeners.iter().filter(|l| l.title == title) {
            shares
                .serve(&net, listener, lobby.clone(), make.clone())
                .await?;
        }
    }

    // The key-value titles have a gate and nothing else yet. Every other role
    // they ask for is named at start-up rather than silently skipped: an
    // operator who configured PES 2013 and got a gate needs to know which of the
    // six services came up.
    // Gate ports dialled by several titles are bound once, after this loop,
    // by a listener that identifies the title of each connection. The HTTP
    // services below note which title each address's requests name, which is
    // one of the things it reads.
    let gate_sightings = net.sightings.clone();
    let shared_plans = config.shared_gates(&listeners);
    type SharedMaker =
        std::sync::Arc<dyn Fn() -> pes_era_keyvalue::pes2021::Pes2021Profile + Send + Sync>;
    let mut shared_makers: Vec<(u16, Title, SharedMaker)> = Vec::new();
    for listener in &listeners {
        if listener.title.era() != pes_proto::Era::KeyValue {
            continue;
        }
        let title = listener.title;
        // Every listener below is stateless, so `serve` never reaches the
        // runtime it is handed. The lobby handle is passed because the signature
        // wants one, not because anything travels over it.
        match listener.role {
            // PES 2014 serves one chain on every role it advertises: its client
            // sends the gate's, the account's and the menu's commands to
            // whichever of the list's addresses it was told (INFERRED from the
            // 2017 generation, whose list names one port for all of them), and
            // a role bound to a narrower chain would answer the others with a
            // context mismatch.
            role if role == pes_proto::ServiceRole::Gate
                || (is_pes2014_shape(title)
                    && matches!(
                        role,
                        pes_proto::ServiceRole::Account
                            | pes_proto::ServiceRole::Menu
                            | pes_proto::ServiceRole::Lobby
                            | pes_proto::ServiceRole::Chat
                    )) =>
            {
                let list = key_value_server_list(&config, title, &listeners, &advertise);
                // The 2021 client learns where to authenticate from this list,
                // so an empty one leaves it with the gate and nothing else.
                // The 2010-2013 client sets INTERNET_FLAG_SECURE on these
                // requests when the URL's port is not 80 (read from its
                // request builder; observed flags 0x80800000 on port 5001),
                // whatever the scheme says. On port 80 it asks for plain
                // HTTP. The 2021 generation's endpoints are plain.
                let generation_2021 = matches!(
                    title,
                    Title::Pes2021
                        | Title::Pes2020
                        | Title::Pes2017
                        | Title::Pes2018
                        | Title::Pes2019
                );
                let scheme = if generation_2021 || config.asset_port == 80 {
                    "http"
                } else {
                    "https"
                };
                let generation_2021 = generation_2021 || is_pes2014_shape(title);
                let base = format!("{scheme}://{advertise}:{}", config.asset_port);
                // Both generations learn where to authenticate from this list,
                // so an empty one leaves a client with the gate and nothing
                // else. They do not read the same kinds, and the older one
                // rejects a list it cannot use rather than ignoring it.
                // Each game gets its own path prefix, which is how the HTTP
                // side later knows which game is asking: those requests carry
                // no user agent and no version. See `generation_urls`.
                let urls = gate_urls(title, &base);
                let urls = Some(urls);
                // The 2021 generation puts every context on this one port, so
                // its listener serves all three rather than the gate alone.
                if generation_2021 {
                    let config = pes_era_keyvalue::pes2021::Pes2021Config {
                        server_list: list.clone(),
                        info: pes_era_keyvalue::gateinfo::GateInfo {
                            urls: urls.clone().unwrap_or_default(),
                            information: announcements.information.clone(),
                            ..Default::default()
                        }
                        .with_versions({
                            let v = match title {
                                Title::Pes2014 | Title::Pes2015 | Title::Pes2016 => {
                                    pes_era_keyvalue::gateinfo::Versions::pes2014()
                                }
                                Title::Pes2018 => pes_era_keyvalue::gateinfo::Versions::pes2018(),
                                Title::Pes2019 => pes_era_keyvalue::gateinfo::Versions::pes2019(),
                                Title::Pes2020 => pes_era_keyvalue::gateinfo::Versions::pes2020(),
                                _ => pes_era_keyvalue::gateinfo::Versions::pes2021(),
                            };
                            if config.pes2021.require_terms || is_pes2014_shape(title) {
                                v
                            } else {
                                v.without_terms()
                            }
                        }),
                        nations: nations_from(&config.pes2021),
                        // One store for the whole deployment: the closure
                        // below builds a profile per connection, a client that
                        // creates its player on one connection asks for it on
                        // the next, and the asset service writes the platform
                        // id it authenticated with into the same place.
                        accounts: accounts.clone(),
                        queue: matchmaking.clone(),
                        phantom_opponent: config.pes2021.phantom_opponent,
                        settings: player_settings.clone(),
                        login: Some(steam_gate.clone()),
                        konami: Some(konami_logins.clone()),
                        online_news: announcements.online_news.clone(),
                        schedule: schedule.clone(),
                        // Held by this listener's config, which every
                        // connection's profile is built from, so the whole
                        // title shares one registry.
                        competitions: Default::default(),
                        cheat: config.integrity.apply(title, config.access.cheat_policy()),
                        myclub: myclub.clone(),
                        myclub_cards: myclub_cards.get(&title).cloned(),
                        team_play_relay: team_play_relay.clone(),
                        match_relay: match_relay.clone(),
                        turn_offer: turn_offer.clone(),
                    };
                    let multiplexed = move || {
                        // The first connection to this title starts loading its
                        // card catalogue in the background, so it is built by the
                        // time a card command arrives; later ones find it done.
                        if let Some(cards) =
                            config.myclub_cards.as_ref().filter(|c| c.claim_prefetch())
                        {
                            let cards = cards.clone();
                            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                                drop(runtime.spawn_blocking(move || {
                                    cards.get();
                                }));
                            }
                        }
                        let p = pes_era_keyvalue::pes2021::profile(title, &config);
                        if sign {
                            p
                        } else {
                            p.unsigned()
                        }
                    };
                    if listener.role == pes_proto::ServiceRole::Gate
                        && !listener.own
                        && shared_plans.iter().any(|p| p.port == listener.port)
                    {
                        shared_makers.push((
                            listener.port,
                            title,
                            std::sync::Arc::new(multiplexed),
                        ));
                        continue;
                    }
                    shares
                        .serve(&net, listener, lobby.clone(), move |_| multiplexed())
                        .await?;
                    continue;
                }

                let info = pes_era_keyvalue::gateinfo::GateInfo {
                    urls: urls.clone().unwrap_or_default(),
                    information: announcements.information.clone(),
                    ..Default::default()
                };
                let gate = move || {
                    let p = match &list {
                        Some(list) => GateProfile::new(title).serving(list.clone()),
                        None => GateProfile::new(title),
                    }
                    .info(info.clone());
                    if sign {
                        p
                    } else {
                        p.unsigned()
                    }
                };
                serve(&net, listener.port, lobby.clone(), gate).await?;
            }
            pes_proto::ServiceRole::Account => {
                let profiles = profile_store.clone();
                // Only the Steam titles read a platform id from this service's
                // CMD_LOGIN, so only they take the Steam gate.
                let login_gate = if matches!(
                    title,
                    Title::Pes2015
                        | Title::Pes2016
                        | Title::Pes2017
                        | Title::Pes2018
                        | Title::Pes2019
                        | Title::Pes2020
                        | Title::Pes2021
                ) {
                    steam_gate.clone()
                } else {
                    login_gate.clone()
                };
                let konami = konami_logins.clone();
                let account = move || {
                    // World-backed: a player created here has to exist on the
                    // connection the client opens next. See
                    // `AccountProfile::with_profiles`.
                    let p = AccountProfile::with_profiles(title, profiles.clone())
                        .with_login_gate(login_gate.clone())
                        .with_konami_logins(konami.clone());
                    if sign {
                        p
                    } else {
                        p.unsigned()
                    }
                };
                shares
                    .serve(&net, listener, lobby.clone(), move |_| account())
                    .await?;
            }
            // Two contexts, one service. The client connects to the `MENU`
            // server-list entry and tags requests `MENU` or `LOBBY` depending on
            // the call site, so a deployment that binds both ports gets the same
            // handler on each.
            // Chat with them: `VDPCHAT` is a third tag reaching the same
            // handlers, because this era's text chat is scoped to a room and the
            // room handler is here. A client that finished registration opens
            // this connection next, and got "Unable to connect." for as long as
            // the port was advertised and unbound (observed).
            pes_proto::ServiceRole::Menu
            | pes_proto::ServiceRole::Lobby
            | pes_proto::ServiceRole::Chat => {
                let blocks = key_value_blocks(&config, title);
                let profiles = profile_store.clone();
                // The queue has to outlive the closure: it is built once and
                // cloned per connection, because the two players being paired
                // arrive on two different sockets.
                let queue = matchmaking.clone();
                let saved_profiles = player_profiles.clone();
                let saved_settings = player_settings.clone();
                let lobby_feed = announcements.lobby.clone();
                let konami = konami_logins.clone();
                let menu = move || {
                    // Both command sets on one service, because both `svrtype`
                    // tags reach one destination and a client works through the
                    // menu's commands and the room's on the same socket.
                    let p = LobbyProfile::menu_and_rooms_with_profiles(
                        title,
                        MenuHandler::default()
                            .with_blocks(blocks.clone())
                            .with_match_queue(queue.clone())
                            .with_player_profiles(saved_profiles.clone())
                            .with_player_settings(saved_settings.clone())
                            .with_lobby_feed(lobby_feed.clone())
                            .with_konami_logins(konami.clone()),
                        profiles.clone(),
                    );
                    if sign {
                        p
                    } else {
                        p.unsigned()
                    }
                };
                shares
                    .serve(&net, listener, lobby.clone(), move |_| menu())
                    .await?;
            }
            // Kept in step with `serves_key_value_role`, which decides what the
            // server list advertises. A role reaching here must be one that
            // predicate rejects, or the client is sent to a dead port.
            role => {
                debug_assert!(
                    !serves_key_value_role(role),
                    "{role:?} is advertised in the server list and not bound",
                );
                tracing::warn!(
                    %title,
                    role = role.as_str(),
                    port = listener.port,
                    "no profile for this role of this title yet; not binding",
                );
            }
        }
    }

    shares
        .bind(&net, config.gate_detect.detect(), lobby.clone())
        .await?;

    for plan in &shared_plans {
        let makers: Vec<(Title, SharedMaker)> = shared_makers
            .iter()
            .filter(|(port, _, _)| *port == plan.port)
            .map(|(_, title, make)| (*title, make.clone()))
            .collect();
        let default = plan.group.default;
        let make = move |title: Title| {
            let (_, make) = makers
                .iter()
                .find(|(t, _)| *t == title)
                .or_else(|| makers.iter().find(|(t, _)| *t == default))
                .or_else(|| makers.first())
                .expect("a shared gate has a profile for each of its titles");
            make()
        };
        serve_shared_gate(
            &net,
            plan,
            config.gate_detect.detect(),
            gate_sightings.clone(),
            lobby.clone(),
            make,
        )
        .await?;
    }

    // The news service, with its own runtime and no domain state.
    //
    // Fixed-binary only. It is the pre-login service that generation's clients
    // dial before anything else, and no key-value client has a reason to. A
    // PES 2021 deployment was binding it on PES6's port 10881, because the port
    // lookup falls back to that when no fixed-binary gate is configured.
    //
    // One per fixed-binary title, each advertising that title's own lobby,
    // menu and login ports on that title's own gate. A single shared one bound
    // only the first title's gate, so a deployment serving PES6 and PES5
    // together left PES5's 16001 unbound and its clients with nowhere to go.
    let mut gate_titles: Vec<Title> = Vec::new();
    // PES 2009's gate is bound above, on a listener that serves the rest of
    // PES 2009 too.
    for l in listeners.iter().filter(|l| {
        l.title.era() == pes_proto::Era::FixedBinary
            && !matches!(l.title, Title::Pes2008 | Title::Pes2009)
    }) {
        if !gate_titles.contains(&l.title) {
            gate_titles.push(l.title);
        }
    }
    if listeners.is_empty() {
        gate_titles.push(served_title);
    }
    let port_for = |title: Title, role: pes_proto::ServiceRole| -> Option<u16> {
        listeners
            .iter()
            .find(|l| l.title == title && l.role == role && !l.own)
            .map(|l| l.port)
    };
    // The in-game ranking pages live on the web panel, when it runs.
    // With no port: see `Config::web_browser_base`.
    let ranking_base = (config.web.port != 0).then(|| config.web_browser_base());
    let mut news = news_config(
        served_title,
        &advertise,
        &config.server_name,
        ranking_base.as_deref(),
        lobby_port,
        menu_port,
        account_port,
    );
    // WE2007 shares PES6's gate port, and one listener serves both.
    let mut bound_gates: Vec<u16> = Vec::new();
    for (i, &title) in gate_titles.iter().enumerate() {
        let gate_port = port_for(title, pes_proto::ServiceRole::Gate)
            .or(title.spec().gate_port)
            .unwrap_or(ports::GAME_PES6);
        let shared_gate = bound_gates.contains(&gate_port);
        // A title on a gate another title already serves has nothing to bind
        // unless it also has a gate port of its own.
        let has_own_gate = listeners
            .iter()
            .any(|l| l.own && l.title == title && l.role == pes_proto::ServiceRole::Gate);
        if shared_gate && !has_own_gate {
            continue;
        }
        bound_gates.push(gate_port);
        let title_news = news_config(
            title,
            &advertise,
            &config.server_name,
            ranking_base.as_deref(),
            port_for(title, pes_proto::ServiceRole::Lobby).unwrap_or(lobby_port),
            port_for(title, pes_proto::ServiceRole::Menu).unwrap_or(menu_port),
            port_for(title, pes_proto::ServiceRole::Account).unwrap_or(account_port),
        );
        if i == 0 {
            news = title_news.clone();
        }
        let news_profile = {
            // An operator's saved news wins once there is any; an empty list
            // means nobody has used the Announcements page yet, and this
            // deployment's own welcome message is what a fresh install showed
            // before that page existed. See `notice`'s identical rule in
            // `pes_service_gate::assets`.
            let default_news = title_news.news.clone();
            let admin_news = announcements.news.clone();
            let online = online_count(title);
            let access = net.access.clone();
            move |peer: SocketAddr| {
                let feed = if admin_news.snapshot().is_empty() {
                    pes_service_gate::NewsFeed::new(default_news.clone())
                } else {
                    admin_news.clone()
                };
                let p = NewsProfile::with_feed(title, title_news.clone(), feed, SystemClock)
                    .with_online(online.clone())
                    .with_access(access.clone(), peer.ip());
                if sign {
                    p
                } else {
                    p.unsigned()
                }
            }
        };
        let (mut news_rt, news_handle) = Runtime::new(
            World::new([]),
            news_profile(SocketAddr::from(([0, 0, 0, 0], 0))),
            QUEUE_DEPTH,
        );
        worlds.spawn(
            format!("news for {title}"),
            async move { news_rt.run().await },
        );
        // A title's own gate port is the same service on another port.
        for own in listeners
            .iter()
            .filter(|l| l.own && l.title == title && l.role == pes_proto::ServiceRole::Gate)
        {
            serve_gate(&net, own.port, news_handle.clone(), news_profile.clone()).await?;
        }
        if !shared_gate {
            serve_gate(&net, gate_port, news_handle, news_profile).await?;
        }
    }
    let host_aliases = client_config::rewrite_aliases(&config);

    // The asset routes, kept to answer on the discovery port too: PES 2019 and
    // PES 2020 ask their gate host for a STUN address over plain HTTP on port
    // 80 before the gate (READ), and a client reached by a hosts file cannot
    // be sent to the asset port.
    let mut asset_routes: Option<pes_service_gate::assets::AssetService> = None;
    // The 2021 generation's out-of-band endpoints, on their own port because
    // the client is told where they are rather than assuming 80. Only bound
    // when that generation is configured; nothing else advertises them.
    // Every key-value title is told this port in its url list, PES 2010 to
    // PES 2013 included, so any of them binds it.
    let discovery_shared = matches!(
        config.http_port(&listeners),
        Ok(Some(port)) if port == config.asset_port
    );
    if listeners
        .iter()
        .any(|l| l.title.era() == pes_proto::Era::KeyValue)
        && config.asset_port != 0
    {
        let mut documents = pes_service_gate::assets::EulaDocuments::default();
        if !config.pes2021.notice_html.is_empty() {
            documents.fallback = config.pes2021.notice_html.clone();
        }
        let live_dir = if config.liveupdate.pes2021_dir.is_empty() {
            config.pes2021.livedata_dir.as_str()
        } else {
            config.liveupdate.pes2021_dir.as_str()
        };
        let live_data = if live_dir.is_empty() {
            Default::default()
        } else {
            let set = pes_service_gate::livedata::LiveDataSet::from_dir_versioned(
                live_dir,
                config.liveupdate.pes2021_version,
            );
            let (lowest, highest) = set.version_range();
            tracing::info!(
                dir = %live_dir,
                dlc = set.dlc().count(),
                variations = set.variations().count(),
                lowest_version = %lowest,
                highest_version = %highest,
                "live data offered to clients",
            );
            set
        };
        let assets = HttpGate::default()
            .with_sightings(gate_sightings.clone())
            .with_assets(pes_service_gate::assets::AssetService {
                binary_documents: Some(std::sync::Arc::new(
                    pes_era_keyvalue::ml_player_params::http_file,
                )),
                key_value_documents: Some(ml_documents(
                    &player_settings,
                    standings.clone(),
                    competition_panels.clone(),
                )),
                eula: documents,
                live_data,
                base_url: format!("http://{advertise}:{}", config.asset_port),
                generation: None,
                // The gate answers CMD_GET_PLAYER_DATA with this id, and its
                // own connection never carries it.
                seen_platform_id: Some({
                    let accounts = accounts.clone();
                    std::sync::Arc::new(move |id: &str| accounts.remember_steam_id(id))
                }),
                konami_issued: Some({
                    let k = konami_logins.clone();
                    let gate = login_gate.clone();
                    std::sync::Arc::new(move |id: &str, secret: &str, account| {
                        k.record(id, secret);
                        if let Some(account) = account {
                            pes_era_keyvalue::account::link_konami_login(&gate, id, account);
                        }
                    })
                }),
                login: Some(login_gate.clone()),
                steam_login: Some(steam_gate.clone()),
                nonsteam: nonsteam_tickets.clone(),
                notice: announcements.notice.clone(),
                konami_limits: konami_limits.clone(),
                standings: standings.clone(),
                avatars: Some(avatar_source(&player_settings)),
                relay_probe: relay_probe.clone(),
                game_relay: game_relay.clone(),
                turn: turn.clone(),
                account: account_state(&player_settings, &myclub),
            });
        let port = config.asset_port;
        asset_routes = assets.assets.clone();
        // One listener when the asset port is the discovery port (a hosts-file
        // deployment puts both on 80): the discovery gate below carries the
        // asset routes as well.
        if !discovery_shared {
            if let Err(e) = serve_http(&net, port, None, {
                let mut g = assets;
                g.host_aliases = host_aliases.clone();
                g
            })
            .await
            {
                tracing::error!(%port, error = %e, "asset service did not bind");
            }
        }
    }

    let host_aliases = client_config::rewrite_aliases(&config);

    // The HTTP discovery service, for the key-value era. Absent for a PES6-only
    // deployment, which has no use for it and no reason to want the privilege
    // binding port 80 costs.
    let http_bind = config
        .http_bind_addr()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string()))?;
    match config.http_port(&listeners) {
        Ok(Some(port)) => {
            let mut http = HttpGate::new(news.clone())
                .with_sightings(gate_sightings.clone())
                .with_info(InfoFiles::new().with_fallback(
                    "An open-source PES server. See github.com/lazanet/revo-server.",
                ));
            http.assets = asset_routes.clone();
            // PES 2008 and PES 2009 reach their web service by host name on
            // the shared port; it answers every GET, so only for those hosts.
            if listeners
                .iter()
                .any(|l| matches!(l.title, Title::Pes2008 | Title::Pes2009))
            {
                http.pes2009_by_host = Some(pes_service_gate::pes2009_web::Pes2009Web {
                    login: Some(login_gate.clone()),
                    text: String::new(),
                    standings: standings.clone(),
                    now: None,
                });
            }
            // A failure here is reported and does not stop the rest: port 80
            // needs privilege, and a deployment that forgot to grant it should
            // still get its binary services rather than nothing at all.
            if let Err(e) = serve_http(&net, port, http_bind, {
                let mut g = http;
                g.host_aliases = host_aliases.clone();
                g
            })
            .await
            {
                tracing::error!(%port, error = %e, "http discovery service did not bind");
            }
        }
        Ok(None) => {}
        Err(e) => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                e.to_string(),
            ))
        }
    }

    // A title's own HTTP ports: the same services, with the title known from
    // the port instead of worked out from each request.
    for own in config.own_http_ports() {
        let title = own.title.as_str();
        let gate = match own.service {
            config::HttpService::Discovery => HttpGate::new(news.clone())
                .with_info(InfoFiles::new().with_fallback(
                    "An open-source PES server. See github.com/lazanet/revo-server.",
                ))
                .for_title(title.to_ascii_uppercase()),
            config::HttpService::Assets => HttpGate::default()
                .with_assets(pes_service_gate::assets::AssetService {
                    binary_documents: Some(std::sync::Arc::new(
                        pes_era_keyvalue::ml_player_params::http_file,
                    )),
                    key_value_documents: Some(ml_documents(
                        &player_settings,
                        standings.clone(),
                        competition_panels.clone(),
                    )),
                    base_url: format!("http://{advertise}:{}", own.port),
                    generation: engine_generation(own.title),
                    seen_platform_id: Some({
                        let accounts = accounts.clone();
                        std::sync::Arc::new(move |id: &str| accounts.remember_steam_id(id))
                    }),
                    konami_issued: Some({
                        let k = konami_logins.clone();
                        let gate = login_gate.clone();
                        std::sync::Arc::new(move |id: &str, secret: &str, account| {
                            k.record(id, secret);
                            if let Some(account) = account {
                                pes_era_keyvalue::account::link_konami_login(&gate, id, account);
                            }
                        })
                    }),
                    login: Some(login_gate.clone()),
                    steam_login: Some(steam_gate.clone()),
                    nonsteam: nonsteam_tickets.clone(),
                    notice: announcements.notice.clone(),
                    konami_limits: konami_limits.clone(),
                    standings: standings.clone(),
                    avatars: Some(avatar_source(&player_settings)),
                    relay_probe: relay_probe.clone(),
                    game_relay: game_relay.clone(),
                    turn: turn.clone(),
                    account: account_state(&player_settings, &myclub),
                    ..Default::default()
                })
                .for_title(title.to_ascii_uppercase()),
            config::HttpService::Pes2009Web => HttpGate::default()
                .with_pes2009_web(pes_service_gate::pes2009_web::Pes2009Web {
                    login: Some(login_gate.clone()),
                    text: String::new(),
                    standings: standings.clone(),
                    now: None,
                })
                .for_title(title.to_ascii_uppercase()),
        };
        tracing::info!(%title, port = own.port, service = ?own.service, "own http port");
        if let Err(e) = serve_http(&net, own.port, None, {
            let mut g = gate;
            g.host_aliases = host_aliases.clone();
            g
        })
        .await
        {
            tracing::error!(port = own.port, error = %e, "own http port did not bind");
        }
    }

    // STUN, so peer-to-peer works without an outside server. Off unless the
    // deployment asks: see `Config::stun_port`.
    if config.stun_port != 0 {
        // The deployment's `bind`, which is the wildcard unless it names one.
        let wildcard = SocketAddr::new(net.bind, config.stun_port);
        // The advertised address, which is both what a client is told to send
        // its second test to and the address this has to answer from. A
        // wildcard bind cannot do the second: to control a datagram's source
        // address you have to bind that address, and binding both 0.0.0.0:P and
        // X:P fails. So configuring an alternate moves the primary off the
        // wildcard as well, and a deployment that does that has to have
        // `advertise_ip` right.
        let announced = SocketAddr::new(
            config
                .advertise_ip
                .parse()
                .unwrap_or(std::net::IpAddr::from([0, 0, 0, 0])),
            config.stun_port,
        );
        // A socket on the wildcard cannot tell which address a request came in
        // on, so it announces the advertised one as the response's origin.
        let options = pes_stun::server::Options {
            software: Some("pes-server".into()),
            advertise: Some(announced.ip()).filter(|ip| !ip.is_unspecified()),
            public: config.stun_public_ip.trim().parse().ok(),
            lan: config.stun_lan_ip.trim().parse().ok(),
            echo_other: config.stun_echo,
            ..Default::default()
        };
        if config.stun_rtt_port != 0 {
            let at = SocketAddr::new(wildcard.ip(), config.stun_rtt_port);
            if let Err(e) = pes_stun::server::serve_rtt(at).await {
                tracing::error!(port = config.stun_rtt_port, error = %e, "rtt responder did not bind");
            }
        }
        // The default alternate is the next port on the same wildcard bind,
        // which needs no address of this host's own; an explicit one binds
        // the advertised address it names.
        let started = match config.alternate(announced) {
            Ok(Some(alternate)) if config.stun_alternate.trim().is_empty() => {
                let alternate = std::net::SocketAddr::new(wildcard.ip(), alternate.port());
                pes_stun::server::serve_with(wildcard, Some(alternate), options).await
            }
            Ok(Some(alternate)) => {
                pes_stun::server::serve_with(announced, Some(alternate), options).await
            }
            Ok(None) => pes_stun::server::serve_with(wildcard, None, options).await,
            Err(e) => {
                tracing::error!(error = %e, "stun alternate address ignored");
                pes_stun::server::serve_with(wildcard, None, options).await
            }
        };
        let stun_up = started.is_ok();
        live_feed.add_endpoint("stun", "STUN", std::sync::Arc::new(move || stun_up));
        if let Err(e) = started {
            // Reported and not fatal, the same way the HTTP service is. A
            // deployment that loses NAT traversal should still get its lobby.
            tracing::error!(port = config.stun_port, error = %e, "stun did not bind");
        }
    }

    // The account panel. Off unless a deployment asks: see
    // `config::WebConfig::port`. A deployment with no database gets the
    // panel anyway - accounts still work, kept in the same in-memory
    // `identity_db` every login already resolves against - but its players
    // list has nothing to read and says so.
    if config.web.port != 0 {
        let storage = if config.database.trim().is_empty() {
            None
        } else {
            match pes_storage_sqlite::SqliteStorage::open(&config.database) {
                Ok(db) => Some(std::sync::Arc::new(std::sync::Mutex::new(db))),
                Err(e) => {
                    tracing::error!(error = %e, "web panel cannot read player records; listing none");
                    None
                }
            }
        };
        // Runtime IP bans an admin added through the panel survive a
        // restart here, merged into the same `AccessPolicy` the config
        // file's own `banned_ips` already loaded into. Only reachable with
        // the panel on, which is also the only way such a ban is ever
        // added, so nothing is lost by not loading it earlier.
        if let Some(storage) = &storage {
            match storage
                .lock()
                .expect("no panic holds this lock")
                .banned_ips()
            {
                Ok(rows) => {
                    for (address, _reason) in rows {
                        if !net.access.ban_entry(&address) {
                            tracing::warn!(address, "unreadable banned_ips row; skipped");
                        }
                    }
                }
                Err(e) => {
                    tracing::error!(error = %e, "could not read banned_ips; runtime IP bans not restored")
                }
            }
        }
        // See `config::Config::notify_channels` and `notify`'s module doc:
        // an explicit `[notify] channels` is honored as given, and an empty
        // one falls back to what this project did before the notifier
        // existed (mail alone when `[email]` is configured) plus an in-game
        // courtesy otherwise.
        let notifier = notify::NotifierChain::new(
            config
                .notify_channels()
                .into_iter()
                .map(|channel| -> std::sync::Arc<dyn notify::AccountNotifier> {
                    match channel {
                        config::NotifyChannel::Game => std::sync::Arc::new(
                            notify::GameChatNotifier::new(lobby.clone(), online_board.clone()),
                        ),
                        config::NotifyChannel::Email => std::sync::Arc::new(
                            notify::SmtpNotifier::new(identity_db.clone(), config.email.clone()),
                        ),
                        // `Config::notify_channels` already dropped this
                        // channel if `webhook_url` were empty.
                        config::NotifyChannel::Webhook => std::sync::Arc::new(
                            notify::WebhookNotifier::new(config.notify.webhook_url.clone()),
                        ),
                    }
                })
                .collect(),
        );
        let app = web::WebApp::new(
            identity_db.clone(),
            storage,
            web_events.clone(),
            std::sync::Arc::new(config.clone()),
            steam_verify_mode,
            std::sync::Arc::new(steam_verify::HttpSteamProfileFetcher::default()),
            std::sync::Arc::new(steam_openid::HttpSteamOpenIdVerifier::default()),
            announcements.clone(),
        )
        .with_account_creation(account_creation.clone())
        .with_online(online_board.clone())
        .with_rooms(room_board.clone())
        .with_lobbies(lobby_board.clone())
        .with_groups(group_board.clone())
        .with_public_board(public_board.clone())
        .with_pes6_cups_admin(web_pes6_cups::Pes6CupsAdmin::new(
            pes6_cups.clone(),
            pes6_cups_set.clone(),
        ))
        .with_schedule_admin(web_schedule::ScheduleAdmin::new(
            schedule.clone(),
            schedule_set.clone(),
        ))
        .with_tournaments(web_events::EventsView {
            schedule: schedule.clone(),
            settings: player_settings.clone(),
        })
        .with_clubs(web_clubs::ClubsView {
            settings: player_settings.clone(),
            names: web_clubs::ClubNames::new(&myclub_cards, myclub.clone()),
        })
        .with_live_centre(live_feed.clone(), team_names.clone())
        .with_shutdown_schedule(shutdown_schedule.clone())
        .with_runtime(lobby.clone())
        .with_notifier(notifier)
        .with_access(net.access.clone())
        .with_rank_ties(config.ranking.ties)
        .with_ops_view(ops_view.clone())
        .with_observe(client_errors.clone(), early_ends.clone())
        .with_konami_logins(konami_logins.clone())
        .with_pes4_lobby(pes4_lobby.clone());
        if let Err(e) = serve_web(&net, config.web.port, app).await {
            tracing::error!(port = config.web.port, error = %e, "web panel did not bind");
        }
    }

    // `/healthz`, `/readyz` and `/metrics`. Off by default; see
    // `config::ObservabilityConfig`.
    if config.observability.port != 0 {
        let bind = config
            .observability_bind_addr()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string()))?;
        if let Err(e) = metrics::serve(
            bind,
            config.observability.port,
            net.limits.clone(),
            net.http_timeout,
            ops_status.clone(),
        )
        .await
        {
            tracing::error!(port = config.observability.port, error = %e, "health/metrics did not bind");
        }
    }

    // Scheduled, rotated backups of `config.database`. Off unless a
    // deployment names a directory and a nonzero interval; see
    // `config::BackupConfig` and `crate::backup`.
    if !config.backup.dir.trim().is_empty() && !config.backup.interval().is_zero() {
        if config.database.trim().is_empty() {
            tracing::warn!("backup.dir is set but database is empty; there is nothing to back up");
        } else {
            let status = ops_status.clone();
            backup::spawn_scheduled(
                config.database.clone(),
                std::path::PathBuf::from(&config.backup.dir),
                config.backup.keep,
                config.backup.interval(),
                move |at| status.record_backup(at),
            );
            tracing::info!(
                dir = %config.backup.dir,
                interval_secs = config.backup.interval_secs,
                keep = config.backup.keep,
                "scheduled backups on",
            );
        }
    }

    // A shutdown scheduled on the admin panel: every player is warned when it
    // is set and every five minutes until it comes (inferred cadence), then
    // the process takes the same graceful path as `SIGTERM` (below).
    {
        let schedule = shutdown_schedule.clone();
        let world = lobby.clone();
        tokio::spawn(async move {
            let mut warned: Option<(i64, i64)> = None;
            loop {
                let Some(at) = schedule.get() else {
                    warned = None;
                    // Nothing scheduled: sleep until the panel sets a time.
                    schedule.changed().await;
                    continue;
                };
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                let now = ops::unix_now();
                let minute = now.div_euclid(60);
                let left = (at - now).max(0);
                let due = warned.is_none_or(|(when, last)| {
                    when != at || (left / 60 % 5 == 0 && last != minute)
                });
                if due && left > 0 {
                    world.notify(ops::shutdown_warning(at, now));
                    warned = Some((at, minute));
                }
            }
        });
    }

    // Sanctions: every hour the ones whose time is up end; with
    // `[moderation] enabled`, once a week players who keep disconnecting are
    // warned or banned (`moderation::weekly`).
    {
        let identity = identity_db.clone();
        let world = lobby.clone();
        let database = config.database.clone();
        let enabled = config.moderation.enabled;
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
            let mut checked_week = None;
            loop {
                tick.tick().await;
                let now = ops::unix_now();
                match identity
                    .lock()
                    .expect("no panic holds this lock")
                    .expire_sanctions(now)
                {
                    Ok(lifted) if !lifted.is_empty() => {
                        tracing::info!(count = lifted.len(), "bans ended")
                    }
                    Ok(_) => {}
                    Err(e) => tracing::warn!(error = %e, "could not end sanctions"),
                }
                let week = moderation::week_of(now);
                if !enabled || database.trim().is_empty() || checked_week == Some(week) {
                    continue;
                }
                // The first check after start waits for the next week, so a
                // restart does not sanction twice.
                if checked_week.is_none() {
                    checked_week = Some(week);
                    continue;
                }
                checked_week = Some(week);
                let storage = match pes_storage_sqlite::SqliteStorage::open(&database) {
                    Ok(s) => s,
                    Err(e) => {
                        tracing::warn!(error = %e, "moderation: cannot open the database");
                        continue;
                    }
                };
                let done = moderation::weekly(
                    &mut identity.lock().expect("no panic holds this lock"),
                    &storage,
                    now,
                );
                match done {
                    Ok(done) => {
                        for (account, what) in done {
                            tracing::info!(
                                account = account.get(),
                                ?what,
                                "sanctioned for disconnects"
                            );
                            if matches!(what, moderation::Sanctioned::Banned { .. }) {
                                world.try_send(pes_runtime::RuntimeMsg::Command(
                                    pes_world::Command::AdminDisconnectAccount { account },
                                ));
                            }
                        }
                    }
                    Err(e) => tracing::warn!(error = %e, "moderation: the weekly check failed"),
                }
            }
        });
    }

    // With signups held for approval and a mail relay configured, each admin
    // with a verified address gets one mail a day listing the accounts that
    // wait, and none on a day nothing does. The first is a day after start,
    // so a restart loop does not mail on every start.
    if config.web.signup_approval && config.email.enabled && !config.email.smtp_host.is_empty() {
        let identity = identity_db.clone();
        let email = config.email.clone();
        let server = config.server_name.clone();
        let base_url = config.web_public_url();
        tokio::spawn(async move {
            let day = std::time::Duration::from_secs(86_400);
            let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + day, day);
            loop {
                tick.tick().await;
                let (waiting, admins) = {
                    let identity = identity.lock().expect("no panic holds this lock");
                    (
                        identity.pending_accounts().unwrap_or_default(),
                        identity.admin_emails().unwrap_or_default(),
                    )
                };
                let waiting: Vec<(u32, String)> = waiting
                    .into_iter()
                    .map(|(id, name)| (id.get(), name))
                    .collect();
                let Some((subject, body)) =
                    mail::pending_signup_digest(&waiting, &server, &base_url)
                else {
                    continue;
                };
                let email = email.clone();
                let sent = tokio::task::spawn_blocking(move || {
                    for to in admins {
                        if let Err(e) = mail::send(&email, &to, &subject, &body) {
                            tracing::warn!(error = %e, "signup digest not sent");
                        }
                    }
                })
                .await;
                if let Err(e) = sent {
                    tracing::error!(error = %e, "signup digest task panicked");
                }
            }
        });
    }

    // Who holds the admin panel, for the in-game `#` commands: at start and
    // every minute, so a grant on the panel reaches the game without a
    // restart.
    {
        let world = lobby.clone();
        let identity = identity_db.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(60));
            loop {
                tick.tick().await;
                let admins = identity
                    .lock()
                    .expect("no panic holds this lock")
                    .admin_accounts();
                match admins {
                    Ok(accounts) => {
                        let _ = world.try_send(pes_runtime::RuntimeMsg::Command(
                            pes_world::Command::SetAdmins { accounts },
                        ));
                    }
                    Err(e) => tracing::warn!(error = %e, "could not read the admin accounts"),
                }
            }
        });
    }

    // The World's own clock: chat history owed a few seconds after a lobby
    // entry, and the daily jobs, run on a tick rather than on a request.
    {
        let world = lobby.clone();
        let connections = net.limits.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(ops::world_tick_period(connections.open())).await;
                // A full queue skips a tick; the next one catches up.
                let _ = world.try_send(pes_runtime::RuntimeMsg::Command(pes_world::Command::Tick));
            }
        });
    }

    // Monthly fixed-binary seasons: the World closes the season at the time
    // `config::next_season_close` names, then waits for the next one.
    if config.seasons.enabled {
        let world = lobby.clone();
        tokio::spawn(async move {
            loop {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                let close = config::next_season_close(now);
                tokio::time::sleep(std::time::Duration::from_secs((close - now).max(1) as u64))
                    .await;
                if !world.try_send(pes_runtime::RuntimeMsg::Command(
                    pes_world::Command::CloseSeason,
                )) {
                    tracing::error!(
                        "the season could not be closed: the game World's queue is full"
                    );
                }
                tracing::info!("fixed-binary season closed");
                // Past the minute, so the next wait is for next month's.
                tokio::time::sleep(std::time::Duration::from_secs(180)).await;
            }
        });
        tracing::info!("monthly seasons on");
    }

    // Scheduled purge of old `chat_log` rows (`docs/admin.md`'s retention).
    // Off with no database (nothing to purge) or a zero interval, the same
    // "named it, but zero means off" convention as the backup schedule above.
    if !config.database.trim().is_empty() && config.chat.purge_interval_secs > 0 {
        let database = config.database.clone();
        let retention_secs = config.chat.retention_secs;
        let other_retention = config.chat.other_logs_retention_secs;
        let interval_secs = config.chat.purge_interval_secs;
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(interval_secs));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                let database = database.clone();
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                match tokio::task::spawn_blocking(move || {
                    pes_storage_sqlite::SqliteStorage::open(&database).and_then(|db| {
                        let chat = db.purge_chat_log(now, retention_secs)?;
                        let other = if other_retention > 0 {
                            db.purge_other_logs(now, other_retention)?
                        } else {
                            0
                        };
                        Ok(chat + other)
                    })
                })
                .await
                {
                    Ok(Ok(deleted)) if deleted > 0 => {
                        tracing::info!(
                            deleted,
                            "purged old chat, login, disconnect and audit log rows"
                        )
                    }
                    Ok(Ok(_)) => {}
                    Ok(Err(e)) => tracing::error!(error = %e, "chat log purge failed"),
                    Err(e) => tracing::error!(error = %e, "chat log purge task panicked"),
                }
            }
        });
        tracing::info!(
            interval_secs = config.chat.purge_interval_secs,
            retention_secs = config.chat.retention_secs,
            "scheduled chat log purge on",
        );
    }

    // Every title actually served, not one representative. A key-value-only
    // deployment used to report `title=pes6`, because the field came from a
    // fallback meant for the fixed-binary path.
    // In release order, which is `Title`'s own order.
    let served: Vec<&str> = listeners
        .iter()
        .map(|l| l.title)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .map(Title::as_str)
        .collect();
    ops_status.mark_ready();
    tracing::info!(
        pid = std::process::id(),
        workers,
        signed = sign,
        titles = %if served.is_empty() { served_title.as_str().to_string() } else { served.join(", ") },
        "all services up",
    );
    tokio::select! {
        signal = async {
            tokio::select! {
                s = ops::next_signal() => s,
                _ = shutdown_schedule.fired() => ops::ShutdownSignal::Scheduled,
            }
        } => {
            tracing::info!(%signal, "shutdown signal received");
            // A second signal from here on exits at once: an operator who
            // signals twice has already said the graceful wait is too long.
            ops::exit_at_once_on_a_second_signal();
            net.accepting.close();

            let anyone_playing = online_board.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|p| p.playing);
            let grace = ops::grace_period(
                std::time::Duration::from_secs(config.shutdown_grace_secs),
                anyone_playing,
            );
            if !grace.is_zero() {
                lobby.notify(format!(
                    "This server is shutting down in {} seconds.",
                    grace.as_secs(),
                ));
                tracing::info!(seconds = grace.as_secs(), "waiting out the grace period before flushing and exiting");
                tokio::time::sleep(grace).await;
            }

            // A manual, on-demand backup as the last thing before exit, when
            // one is configured: whatever the last scheduled backup missed
            // since it ran is covered by the write-ahead log's own replay at
            // the next start-up regardless (see `crate::durability`), so this
            // is a convenience for an operator who wants a snapshot taken
            // right at shutdown, not a requirement for correctness.
            if !config.backup.dir.trim().is_empty() && !config.database.trim().is_empty() {
                match backup::backup_if_changed(&config.database, std::path::Path::new(&config.backup.dir), config.backup.keep) {
                    Ok(Some(path)) => {
                        ops_status.record_backup(std::time::SystemTime::now());
                        tracing::info!(path = %path.display(), "backup written before shutdown");
                    }
                    Ok(None) => {
                        ops_status.record_backup(std::time::SystemTime::now());
                        tracing::info!("nothing written since the last backup; none taken before shutdown");
                    }
                    Err(e) => tracing::error!(error = %e, "backup before shutdown failed"),
                }
            }

            // Returning here is what lets the write-ahead log's drain finish:
            // dropping the tokio runtime at the end of `main` drops every
            // task this function spawned, including the lobby runtime's own
            // copy of the event sink, which closes the channel `drain` reads
            // and lets it flush and exit - see `durability::start`'s doc
            // comment and `durability::drain`'s tail.
            tracing::info!("flushing and exiting");
            Ok(())
        }
        (name, why) = worlds.first_to_end() => {
            ops_status.mark_unhealthy();
            tracing::error!(task = %name, "{why}; exiting so a supervisor can restart the server");
            Err(std::io::Error::other(format!("the {name} runtime {why}")))
        }
    }
}

/// The runtime tasks that own a World, by name.
///
/// A connection task that panics ends only itself. One of these ending, by a
/// panic or otherwise, is different: nothing restarts it in place, because its
/// World is the only copy of every session it held.
#[derive(Default)]
struct WorldTasks {
    set: tokio::task::JoinSet<()>,
    names: std::collections::HashMap<tokio::task::Id, String>,
}

impl WorldTasks {
    fn spawn(
        &mut self,
        name: impl Into<String>,
        task: impl std::future::Future<Output = ()> + Send + 'static,
    ) {
        let handle = self.set.spawn(task);
        self.names.insert(handle.id(), name.into());
    }

    /// Wait for the first one to end, and say which and how. Pending forever
    /// when there are none, so a caller selecting on it waits for its other
    /// branches.
    async fn first_to_end(&mut self) -> (String, String) {
        let Some(ended) = self.set.join_next_with_id().await else {
            return std::future::pending().await;
        };
        let (id, why) = match ended {
            Ok((id, ())) => (id, "returned".to_string()),
            Err(e) if e.is_panic() => {
                let id = e.id();
                (
                    id,
                    format!("panicked: {}", panic_message(e.into_panic().as_ref())),
                )
            }
            Err(e) => (e.id(), format!("was cancelled: {e}")),
        };
        (
            self.names.remove(&id).unwrap_or_else(|| "unnamed".into()),
            why,
        )
    }
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a non-text panic payload".into())
}

/// Route panics through the log as well as stderr.
///
/// With unwinding on, a panic in a connection task ends that task and the
/// server carries on. The default hook writes to stderr alone, which a
/// deployment reading its structured log would never see.
fn log_panics() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!(
            thread = std::thread::current().name().unwrap_or("unnamed"),
            location = %info.location().map(|l| l.to_string()).unwrap_or_default(),
            "panic: {}",
            panic_message(info.payload()),
        );
        default(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_admin_password_is_refused() {
        assert!(check_admin_password("").is_err());
        assert!(check_admin_password("short").is_err());
        assert!(check_admin_password("long-enough").is_ok());
    }

    /// Each gate's welcome names its own game: a PES5 client was told it had
    /// reached "an open-source PES6 server".
    #[test]
    fn the_default_notice_names_the_gates_title() {
        let text = |title: Title| {
            news_config(title, "127.0.0.1", "s", None, 1, 2, 3).news[0]
                .text
                .clone()
        };
        assert_eq!(
            text(Title::Pes5),
            "An open-source PES 5 server. See github.com/lazanet/revo-server."
        );
        assert!(text(Title::Pes6).contains("PES 6"));
        assert!(!text(Title::We9).contains("PES"));
    }

    /// An avatar a PES 2021 player uploads through its chain is the one the
    /// asset service hands back for its `pid`, from the store this server
    /// wires the two together with.
    #[test]
    fn an_uploaded_avatar_is_served_back_over_http() {
        use pes_era_keyvalue::service::ContextHandler;
        use pes_proto::KvMessage;
        const PID: i64 = 141_458_799;
        let config = pes_era_keyvalue::pes2021::Pes2021Config::default();
        let conn = pes_world::ConnId(0x2021_a7a7);
        let mut world = World::new([]);
        world.apply(pes_world::Command::Connected {
            conn,
            title: Title::Pes2021,
        });
        config.accounts.create("p");
        let steam_id = 0x0110_0001_0000_0000u64 | PID as u64;
        config.accounts.remember_steam_id(&steam_id.to_string());
        let chain = pes_era_keyvalue::pes2021::profile(Title::Pes2021, &config);
        let request = |command: &str| {
            let mut m = KvMessage::new();
            m.set_text("msg", command).set_num("rqid", 1);
            m
        };
        let mut login = request("CMD_LOGIN");
        login.set_text("username", &format!("{steam_id:x}"));
        let mut select = request("CMD_SET_CURRENTPLAYER");
        select.set_num("player_id", 1);
        let mut upload = request("CMD_SET_AVATAR");
        upload
            .set_num("pid", PID)
            .set_num("avatar_data_size", 3)
            .set_text("avatar_data", "QUJD")
            .set_text("avatar_md5", "m");
        for step in [login, select, upload] {
            chain.handler().answer(&step);
            let effect = chain
                .handler()
                .world_side_effect(conn, &step)
                .expect("reaches the World");
            world.apply(effect);
        }

        let assets = pes_service_gate::assets::AssetService {
            avatars: Some(avatar_source(&config.settings)),
            ..Default::default()
        };
        let reply = assets
            .route(&pes_service_gate::http::HttpRequest {
                method: "POST".into(),
                path: "//avatar/service/AVATAR".into(),
                query: String::new(),
                host: String::new(),
                user_agent: String::new(),
                cookie: String::new(),
                body: format!(
                    "msgid=CMD_GET_AVATAR_HTTP&rqid=6&urltype=AVATAR&client=NETCLIENT&pid={PID}"
                ),
                peer: None,
                forwarded_for: None,
                forwarded_chain: Vec::new(),
            })
            .expect("routed");
        let has = |needle: &[u8]| reply.body.windows(needle.len()).any(|w| w == needle);
        assert!(
            has(b"avatar_data") && has(b"QUJD"),
            "{:?}",
            String::from_utf8_lossy(&reply.body)
        );
    }

    /// A 2021-generation title served only on an own gate port still hands
    /// out its server list, naming the game's own gate port, which the client
    /// hook moves. Without it the gate refused `CMD_GET_SVRLIST` and PES 2017
    /// stopped at `CODE:IDGG145` (observed).
    #[test]
    fn a_title_on_an_own_gate_still_lists_its_servers() {
        let config = config::Config::from_toml(
            "advertise_ip = \"192.0.2.1\"\n\n\
             [[titles]]\ntitle = \"pes2021\"\n\n\
             [[titles]]\ntitle = \"pes2017\"\nports = { gate = 0 }\nown_ports = { gate = 20000 }\n\
             serve_server_list = true\n",
        )
        .expect("parses");
        let listeners = config.listeners().expect("listeners");
        let list = key_value_server_list(&config, Title::Pes2017, &listeners, "192.0.2.1")
            .expect("a server list");
        let gate = Title::Pes2017.spec().gate_port.expect("a gate port");
        assert!(!list.entries.is_empty());
        assert!(
            list.entries.iter().all(|e| e.port == gate),
            "{:?}",
            list.entries
        );
    }

    /// PES 2014's client keeps one record per `svrtype` from the list and
    /// connects to the GATE, ACCOUNT and MENU records by their own address and
    /// port (READ: the connect step looks the record up by those three names
    /// and takes host and port from it, `docs/pes2014-bringup.md`), so each
    /// service is advertised on the port its listener is bound to. The MENU
    /// entry in particular must not name the gate's port: the client's second
    /// connection goes there.
    #[test]
    fn pes2014_advertises_each_service_on_its_own_port() {
        let config = config::Config::from_toml(
            "advertise_ip = \"192.0.2.9\"\n\n\
             [[titles]]\ntitle = \"pes2014\"\n\
             ports = { gate = 9010, account = 9011, menu = 9012, chat = 9013 }\n\
             serve_server_list = true\n",
        )
        .expect("parses");
        let listeners = config.listeners().expect("listeners");
        let list = key_value_server_list(&config, Title::Pes2014, &listeners, "192.0.2.9")
            .expect("a server list");
        let mut seen: Vec<(String, String, u16)> = list
            .entries
            .iter()
            .map(|e| (e.context.svrtype().to_string(), e.address.clone(), e.port))
            .collect();
        seen.sort();
        let want = |t: &str, port: u16| (t.to_string(), "192.0.2.9".to_string(), port);
        let mut expected = vec![
            want("GATE", 9010),
            want("ACCOUNT", 9011),
            want("MENU", 9012),
            want("VDPCHAT", 9013),
        ];
        expected.sort();
        assert_eq!(seen, expected);
    }

    /// PES 2015 and PES 2016 advertise the roles PES 2014's profile serves, each
    /// on its own port, with the gate on the client's own 15800.
    #[test]
    fn pes2015_and_pes2016_advertise_the_roles_pes2014_serves() {
        for (id, title) in [("pes2015", Title::Pes2015), ("pes2016", Title::Pes2016)] {
            let config = config::Config::from_toml(&format!(
                "advertise_ip = \"192.0.2.9\"\n\
                 [[titles]]\ntitle = \"{id}\"\n\
                 ports = {{ gate = 15800, account = 15801, menu = 15802, chat = 15803 }}\n\
                 serve_server_list = true\n"
            ))
            .expect("parses");
            let listeners = config.listeners().expect("listeners");
            let list =
                key_value_server_list(&config, title, &listeners, "192.0.2.9").expect("a list");
            let mut seen: Vec<(String, u16)> = list
                .entries
                .iter()
                .map(|e| (e.context.svrtype().to_string(), e.port))
                .collect();
            seen.sort();
            let mut expected = vec![
                ("GATE".to_string(), 15800),
                ("ACCOUNT".to_string(), 15801),
                ("MENU".to_string(), 15802),
                ("VDPCHAT".to_string(), 15803),
            ];
            expected.sort();
            assert_eq!(seen, expected, "{id}");
        }
    }

    /// A World task that panics is named, with its panic, while one that is
    /// still running is left alone. `run` turns this into a non-zero exit.
    #[tokio::test]
    async fn a_world_task_that_panics_is_reported_by_name() {
        let mut worlds = WorldTasks::default();
        worlds.spawn("steady", std::future::pending::<()>());
        worlds.spawn("broken", async { panic!("the world broke") });
        let (name, why) =
            tokio::time::timeout(std::time::Duration::from_secs(5), worlds.first_to_end())
                .await
                .expect("the panicking task is reported");
        assert_eq!(name, "broken");
        assert!(why.contains("the world broke"), "{why}");
    }

    /// One that returns is reported too: a World's `run` only returns when
    /// every handle to it is gone, which in this process is never on purpose.
    #[tokio::test]
    async fn a_world_task_that_returns_is_reported() {
        let mut worlds = WorldTasks::default();
        worlds.spawn("done", async {});
        let (name, why) = worlds.first_to_end().await;
        assert_eq!((name.as_str(), why.as_str()), ("done", "returned"));
    }
}
