//! The policy, and the file it is read from.
//!
//! The file is one `[[server]]` entry per server a program talks to: the names
//! that mean it, where they go, what happens to HTTPS for it, and which of its
//! ports are moved. Nothing in it is specific to one game.
//!
//! Nothing here touches Windows, so the part of the hook most likely to be
//! wrong is the part that can be tested on the build machine.

use std::collections::{BTreeMap, HashMap};
use std::net::Ipv4Addr;

use serde::Deserialize;

use crate::ports::PortMap;
use crate::registry::VirtualRegistry;

/// Where a server entry's names go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Answer with this address without consulting the real resolver.
    Redirect(Ipv4Addr),
    /// Answer with whatever this name resolves to.
    ///
    /// Kept as a name rather than resolved once at load, so a server that moves
    /// is followed without restarting the game, and so an entry can point at a
    /// dynamic DNS name.
    RedirectHost(String),
    /// Call through unchanged.
    System,
    /// Fail the lookup as if the name did not exist.
    Block,
}

impl Action {
    fn parse(s: &str) -> Result<Self, String> {
        match s {
            "system" => return Ok(Action::System),
            "block" => return Ok(Action::Block),
            _ => {}
        }
        if let Ok(ip) = s.parse::<Ipv4Addr>() {
            return Ok(Action::Redirect(ip));
        }
        // A target whose labels are all numeric was meant to be an address, so
        // a typo in one stays an error instead of becoming a hostname that will
        // never resolve.
        if !s.is_empty()
            && s.split('.')
                .all(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(format!("`{s}` is not a valid IPv4 address"));
        }
        if is_hostname(s) {
            return Ok(Action::RedirectHost(s.to_ascii_lowercase()));
        }
        Err(format!(
            "`{s}` is not an address, a hostname, `system`, or `block`"
        ))
    }
}

/// Whether a string can be a name a resolver would accept.
fn is_hostname(s: &str) -> bool {
    let s = s.trim_end_matches('.');
    if s.is_empty() || s.len() > 253 {
        return false;
    }
    s.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

/// How hard to work at keeping the hook installed.
///
/// A crash inside a hook looks exactly like a crash in the game, so the
/// installer is turnable-down: `once` stops re-scanning after the first pass,
/// and `off` loads the DLL and patches nothing, which is the setting that says
/// whether this DLL is responsible for a problem at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Off,
    Once,
    Watch,
}

impl Mode {
    fn parse(s: &str) -> Result<Self, String> {
        match s {
            "off" => Ok(Mode::Off),
            "once" => Ok(Mode::Once),
            "watch" => Ok(Mode::Watch),
            other => Err(format!("`{other}` is not `watch`, `once`, or `off`")),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    #[serde(default = "default_log")]
    log: String,
    #[serde(default = "default_action")]
    default: String,
    #[serde(default = "default_mode")]
    mode: String,
    #[serde(default)]
    pretend_date: String,
    #[serde(default)]
    log_exits: bool,
    #[serde(default)]
    steam_id: String,
    #[serde(default)]
    steam_secret: String,
    #[serde(default)]
    bind_ip: String,
    #[serde(default)]
    dump_image: String,
    #[serde(default = "default_dump_after")]
    dump_after: u32,
    #[serde(default)]
    log_registry: bool,
    #[serde(default)]
    log_datagrams: bool,
    #[serde(default)]
    server: Vec<RawServer>,
    #[serde(default)]
    registry: Vec<RawRegistryKey>,
    #[serde(default)]
    pes4: Option<crate::pes4::RawPes4>,
    #[serde(default)]
    patch: Vec<crate::patch::RawPatch>,
    #[serde(default)]
    memory_write: Vec<crate::memwrite::RawMemoryWrite>,
    #[serde(default)]
    import_table: Vec<RawImportTable>,
    #[serde(default)]
    load: Vec<RawLoad>,
}

/// One `[[load]]`: a further DLL to load into the game once the hook runs.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLoad {
    /// A file name beside this DLL, or an absolute path.
    dll: String,
    /// Executable file names this applies to, as a server entry's `exe`.
    #[serde(default)]
    exe: Vec<String>,
}

/// One `[[import_table]]`. See [`parse_import_table`].
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawImportTable {
    range: String,
    /// Executable file names this applies to, as a server entry's `exe`.
    #[serde(default)]
    exe: Vec<String>,
}

/// Whether an entry scoped to `wanted` applies to the running executable.
fn exe_applies(wanted: &[String], running: Option<&str>) -> bool {
    wanted.is_empty() || running.is_some_and(|r| wanted.iter().any(|w| w.eq_ignore_ascii_case(r)))
}

/// Unknown keys are an error, because the failure they otherwise cause is
/// silent. A top-level setting written below the first `[[server]]` header
/// belongs to that entry as far as TOML is concerned, so it would be accepted,
/// ignored, and leave the operator looking at a hook that did nothing.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawServer {
    hosts: Vec<String>,
    #[serde(default = "default_action")]
    to: String,
    #[serde(default)]
    tls: Option<String>,
    #[serde(default)]
    ports: BTreeMap<String, u16>,
    /// A domain the HTTP stack is pointed at instead of the listed names. See
    /// [`crate::rewrite`].
    #[serde(default)]
    rewrite_suffix: Option<String>,
    /// Executable file names (case-insensitive) this entry applies to. Empty
    /// means every process. See [`Policy::parse_for_exe`].
    #[serde(default)]
    exe: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRegistryKey {
    key: String,
    #[serde(default)]
    values: toml::Table,
    /// Answered only where the machine's own key lacks the value.
    #[serde(default)]
    defaults: toml::Table,
}

/// One `[[import_table]]`'s `range`, `"0xcda000-0xcda800"`: the address range of an
/// import address table that a packed executable fills in itself. Its own
/// import directory describes only the packer's few imports, so the module
/// walk never reaches these slots; they are matched by the address bound into
/// them, as every other slot is.
pub fn parse_import_table(s: &str) -> Result<(usize, usize), String> {
    let hex = |v: &str| {
        let v = v.trim();
        usize::from_str_radix(v.strip_prefix("0x").unwrap_or(v), 16)
            .map_err(|_| format!("`{v}` is not hex"))
    };
    let (a, b) = s
        .split_once('-')
        .ok_or_else(|| format!("`{s}` is not `start-end`"))?;
    let (a, b) = (hex(a)?, hex(b)?);
    if a >= b || a % 4 != 0 {
        return Err(format!("`{s}` is not an aligned, non-empty range"));
    }
    Ok((a, b))
}

fn default_log() -> String {
    "pes-dnshook.log".to_string()
}

fn default_action() -> String {
    "system".to_string()
}

fn default_dump_after() -> u32 {
    120
}

fn default_mode() -> String {
    "watch".to_string()
}

/// What happens to HTTPS requests to a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tls {
    /// Left alone: certificates are checked as normal.
    Check,
    /// The certificate is accepted without checking. See `tls_hooks.rs`.
    SkipVerify,
    /// Sent as plain HTTP to the same host and port, so the server needs no
    /// TLS at all. See `tls_hooks.rs`.
    Strip,
}

impl Tls {
    fn parse(s: Option<&str>) -> Result<Self, String> {
        match s {
            None | Some("check") => Ok(Tls::Check),
            Some("skip-verify") => Ok(Tls::SkipVerify),
            Some("strip") => Ok(Tls::Strip),
            Some(other) => Err(format!(
                "`{other}` is not `check`, `skip-verify`, or `strip`"
            )),
        }
    }
}

/// One `[[server]]` entry: the names that mean one server, and how to reach it.
#[derive(Debug, Clone)]
pub struct Server {
    /// The names as written, for the log.
    pub hosts: Vec<String>,
    /// Where lookups of those names go.
    pub to: Action,
    pub tls: Tls,
    /// Ports moved on connections to this server. See [`crate::ports`].
    pub ports: PortMap,
    /// Normalized `rewrite_suffix`: the game's HTTP requests to this entry's
    /// names go to one label under it instead. See [`crate::rewrite`].
    pub rewrite_suffix: Option<String>,
    /// Addresses known from the file to be this server's: the `to` address,
    /// and any address listed among `hosts`. A hostname `to` adds its
    /// addresses when it is looked up.
    pub addresses: Vec<Ipv4Addr>,
}

impl Server {
    /// A short name for log lines.
    pub fn name(&self) -> &str {
        self.hosts.first().map(String::as_str).unwrap_or("?")
    }
}

/// A compiled policy. Entries are parsed once at load so a lookup on the game's
/// own thread never does any work that can fail.
#[derive(Debug, Clone)]
pub struct Policy {
    pub log: String,
    pub mode: Mode,
    /// A UTC date the game should believe it is, or empty to leave the clock
    /// alone. See [`crate::clock`] for why a title would need this.
    pub pretend_date: String,
    /// Log the call stack when the process chooses to exit.
    ///
    /// Off by default. A title that quits for its own reasons is not this
    /// hook's business, and the stack walk is only worth its cost to somebody
    /// investigating an exit that has no crash dialog behind it.
    pub log_exits: bool,
    /// The 64-bit Steam id the game is told it runs as, instead of the signed-in
    /// account's. Empty, the default, changes nothing. See `steam_hooks.rs`.
    pub steam_id: Option<u64>,
    /// The secret issued with a non-Steam `steam_id`. With it set, the ticket
    /// the game asks Steam for is replaced by one signed with this secret; see
    /// `nonsteam.rs`. `DNSHOOK_STEAM_SECRET` in the environment wins. Empty,
    /// the default, leaves the Steam ticket alone.
    pub steam_secret: Option<String>,
    /// A per-client source address for running several clients on one host:
    /// every IPv4 socket the game leaves unbound is bound to it, so its
    /// datagrams and connections carry it as their source. `DNSHOOK_BIND_IP`
    /// in the environment wins. Empty, the default, changes nothing. See
    /// `bind_hooks.rs`.
    pub bind_ip: Option<std::net::Ipv4Addr>,
    /// Write the running executable's image to this file, relative to the
    /// DLL, `dump_after` seconds after start. Empty, the default, writes
    /// nothing. See `dump.rs`.
    pub dump_image: String,
    pub dump_after: u32,
    /// Keys answered from the config instead of the machine. See
    /// [`crate::registry`].
    pub registry: VirtualRegistry,
    /// Log every registry key the game opens, virtual or not. For finding out
    /// which keys a title reads before configuring any.
    pub log_registry: bool,
    /// Log the datagrams the game sends and receives: the first ones to and
    /// from each address, with their length and first bytes. For reading a
    /// title's peer-to-peer traffic where no capture tool can run.
    pub log_datagrams: bool,
    pub servers: Vec<Server>,
    /// PES4's relay pairing, when the `[pes4]` table is present and applies
    /// to the running executable. See [`crate::pes4`].
    pub pes4: Option<crate::pes4::Pes4>,
    /// Code bytes changed in the running executable. See [`crate::patch`].
    pub patches: Vec<crate::patch::Patch>,
    /// Data bytes written once their object exists, from `[[memory_write]]`
    /// entries that apply to the running executable. See [`crate::memwrite`].
    pub memory_writes: Vec<crate::memwrite::MemoryWrite>,
    /// Address ranges, `start..end`, holding import slots the executable's
    /// own import directory does not describe, from `[[import_table]]`
    /// entries that apply to the running executable. See
    /// [`parse_import_table`].
    pub import_tables: Vec<(usize, usize)>,
    /// Further DLLs to load, in order, from `[[load]]` entries that apply to
    /// the running executable. A title-specific fix ships as its own DLL and
    /// this hook loads it, so the game needs one proxy DLL and no injector.
    pub load: Vec<String>,
    default: Action,
    /// Name to server index.
    exact: HashMap<String, usize>,
    /// `(suffix, server)`, longest suffix first, so the most specific wildcard
    /// wins regardless of the order entries appear in the file.
    wildcard: Vec<(String, usize)>,
    /// The server with a bare `*` among its hosts, which takes any name no
    /// other entry did.
    catch_all: Option<usize>,
}

impl Policy {
    /// Parse a policy for whichever process is running now, off Windows this
    /// is not knowable, so entries scoped by `exe` are dropped. See
    /// [`Self::parse_for_exe`], which every real caller wants and which this
    /// only exists to keep the many call sites (and the file format doc)
    /// that predate `exe` unchanged.
    pub fn parse(text: &str) -> Result<Self, String> {
        Self::parse_for_exe(text, None)
    }

    /// Parse a policy, keeping only `[[server]]` entries whose `exe` list (if
    /// any) matches `exe_name`'s basename, case-insensitively - Windows file
    /// names are. An entry with no `exe` list always applies. `exe_name` is
    /// `None` when the running executable could not be determined; a
    /// filtered entry can then never be confirmed to apply and is dropped,
    /// which is the safe default for a check that exists only to keep two
    /// titles served from one address from colliding in the client hook's
    /// port-move logic (see the module doc on [`crate::ports`]).
    ///
    /// Filtering happens before the duplicate-host check below, which is
    /// what lets the same host appear in two entries with disjoint `exe`
    /// filters - PES6 and WE2007 both hardcode
    /// `pes6gate-ec.winning-eleven.net`, and a combined config installed
    /// beside both executables needs one entry per game.
    pub fn parse_for_exe(text: &str, exe_name: Option<&str>) -> Result<Self, String> {
        let raw: RawConfig = toml::from_str(text).map_err(|e| e.to_string())?;
        let default = Action::parse(&raw.default).map_err(|e| format!("in `default`: {e}"))?;
        let mode = Mode::parse(&raw.mode).map_err(|e| format!("in `mode`: {e}"))?;

        let mut servers = Vec::new();
        let mut exact = HashMap::new();
        let mut wildcard = Vec::new();
        let mut catch_all = None;
        // Where each name was claimed, so a name in two entries is reported
        // with both instead of one silently winning.
        let mut claimed: HashMap<String, String> = HashMap::new();

        for (raw_index, entry) in raw.server.into_iter().enumerate() {
            let label = entry.hosts.first().cloned().unwrap_or_default();
            let context = |e: String| format!("in the server entry for `{label}`: {e}");
            if entry.hosts.is_empty() {
                return Err(format!("server entry {} lists no hosts", raw_index + 1));
            }
            let to = Action::parse(&entry.to).map_err(context)?;
            let tls = Tls::parse(entry.tls.as_deref()).map_err(context)?;
            let ports = PortMap::parse(&entry.ports).map_err(context)?;
            let rewrite_suffix = match entry.rewrite_suffix.as_deref() {
                None => None,
                Some(raw) => {
                    let suffix = crate::rewrite::normalize_suffix(raw).map_err(context)?;
                    // The point of rewriting is a certificate that really
                    // verifies; relaxing or stripping it would hide a wrong name.
                    if tls != Tls::Check {
                        return Err(context(
                            "`rewrite_suffix` needs TLS verification: remove `tls` or set it to `check`"
                                .to_string(),
                        ));
                    }
                    if entry.hosts.iter().any(|h| normalize(h) == "*") {
                        return Err(context(
                            "`rewrite_suffix` cannot be used with a bare `*` host".to_string(),
                        ));
                    }
                    Some(suffix)
                }
            };

            // Validated above like any other entry - a typo must not hide
            // behind a filter that happens not to match today - but an
            // entry scoped to a different executable contributes nothing to
            // this policy, so it is dropped before the host maps below are
            // built.
            if !entry.exe.is_empty() {
                let applies = exe_name.is_some_and(|running| {
                    entry
                        .exe
                        .iter()
                        .any(|wanted| wanted.eq_ignore_ascii_case(running))
                });
                if !applies {
                    continue;
                }
            }

            let index = servers.len();
            let mut addresses = Vec::new();
            if let Action::Redirect(ip) = to {
                addresses.push(ip);
            }
            for host in &entry.hosts {
                let host = normalize(host);
                if let Some(previous) = claimed.insert(host.clone(), label.clone()) {
                    return Err(format!(
                        "`{host}` is listed by both `{previous}` and `{label}`"
                    ));
                }
                if let Ok(ip) = host.parse::<Ipv4Addr>() {
                    if !addresses.contains(&ip) {
                        addresses.push(ip);
                    }
                }
                if host == "*" {
                    catch_all = Some(index);
                } else if let Some(suffix) = host.strip_prefix("*.") {
                    wildcard.push((format!(".{suffix}"), index));
                } else if host.is_empty() || host.contains('*') {
                    return Err(context(format!("`{host}` is not a host pattern")));
                } else {
                    if let (Some(suffix), false) =
                        (&rewrite_suffix, host.parse::<Ipv4Addr>().is_ok())
                    {
                        // The rewritten name belongs to the same entry, so its
                        // lookup follows `to` and its TLS treatment is the entry's.
                        let alias = crate::rewrite::rewrite(&host, suffix);
                        if let Some(previous) = claimed.insert(alias.clone(), label.clone()) {
                            return Err(format!(
                                "`{host}` rewrites to `{alias}`, already claimed by `{previous}`"
                            ));
                        }
                        exact.insert(alias, index);
                    }
                    exact.insert(host, index);
                }
            }
            servers.push(Server {
                hosts: entry.hosts,
                to,
                tls,
                ports,
                rewrite_suffix,
                addresses,
            });
        }
        wildcard.sort_by_key(|w| std::cmp::Reverse(w.0.len()));

        let registry_keys: Vec<(String, toml::Table)> = raw
            .registry
            .iter()
            .map(|k| (k.key.clone(), k.values.clone()))
            .collect();
        let mut registry = VirtualRegistry::from_config(&registry_keys)
            .map_err(|e| format!("in `registry`: {e}"))?;
        for k in raw.registry.iter().filter(|k| !k.defaults.is_empty()) {
            registry
                .add_defaults(&k.key, &k.defaults)
                .map_err(|e| format!("in `registry`: {e}"))?;
        }

        let pes4 = match &raw.pes4 {
            Some(table) => table.compile(
                exe_name.map(exe_basename),
                std::env::var("DNSHOOK_PES4_ROLE").ok().as_deref(),
                std::env::var("DNSHOOK_PES4_CODE").ok().as_deref(),
                std::env::var("DNSHOOK_PES4_SERVER").ok().as_deref(),
                std::env::var("DNSHOOK_PES4_SEAT").ok().as_deref(),
            )?,
            None => None,
        };

        Ok(Policy {
            log: raw.log,
            mode,
            pretend_date: raw.pretend_date,
            log_exits: raw.log_exits,
            // The environment overrides the file, so two instances sharing one
            // game directory can run as two accounts: DNSHOOK_STEAM_ID set but
            // empty means the real one.
            steam_id: match std::env::var("DNSHOOK_STEAM_ID")
                .unwrap_or(raw.steam_id)
                .trim()
            {
                "" => None,
                id => Some(
                    id.parse()
                        .map_err(|_| format!("in `steam_id`: `{id}` is not a 64-bit Steam id"))?,
                ),
            },
            steam_secret: Some(
                std::env::var("DNSHOOK_STEAM_SECRET")
                    .unwrap_or(raw.steam_secret)
                    .trim()
                    .to_string(),
            )
            .filter(|s| !s.is_empty()),
            bind_ip: match std::env::var("DNSHOOK_BIND_IP")
                .unwrap_or(raw.bind_ip)
                .trim()
            {
                "" => None,
                ip => Some(
                    ip.parse()
                        .map_err(|_| format!("in `bind_ip`: `{ip}` is not an IPv4 address"))?,
                ),
            },
            dump_image: raw.dump_image,
            dump_after: raw.dump_after,
            registry,
            log_registry: raw.log_registry,
            log_datagrams: raw.log_datagrams,
            servers,
            pes4,
            import_tables: {
                let mut out = Vec::new();
                for t in &raw.import_table {
                    let range = parse_import_table(&t.range)
                        .map_err(|e| format!("in `import_table`: {e}"))?;
                    if exe_applies(&t.exe, exe_name.map(exe_basename)) {
                        out.push(range);
                    }
                }
                out
            },
            load: {
                let mut out = Vec::new();
                for l in &raw.load {
                    if l.dll.trim().is_empty() {
                        return Err("in `load`: `dll` is empty".to_string());
                    }
                    if exe_applies(&l.exe, exe_name.map(exe_basename)) {
                        out.push(l.dll.clone());
                    }
                }
                out
            },
            patches: {
                let mut out = Vec::new();
                for p in &raw.patch {
                    let compiled = p.compile().map_err(|e| format!("in `patch`: {e}"))?;
                    if exe_applies(p.exe(), exe_name.map(exe_basename)) {
                        out.push(compiled);
                    }
                }
                out
            },
            memory_writes: {
                let mut out = Vec::new();
                for m in &raw.memory_write {
                    let compiled = m.compile().map_err(|e| format!("in `memory_write`: {e}"))?;
                    if exe_applies(&m.exes(), exe_name.map(exe_basename)) {
                        out.push(compiled);
                    }
                }
                out
            },
            default,
            exact,
            wildcard,
            catch_all,
        })
    }

    /// The entry a name belongs to, by index into [`Self::servers`].
    pub fn server_for(&self, host: &str) -> Option<usize> {
        let host = normalize(host);
        if let Some(i) = self.exact.get(&host) {
            return Some(*i);
        }
        for (suffix, i) in &self.wildcard {
            if host.ends_with(suffix.as_str()) {
                return Some(*i);
            }
        }
        // A name under an entry's rewrite suffix that no listed name maps to
        // (a wildcard-matched original) still belongs to that entry.
        if let Some(i) = self.servers.iter().position(|s| {
            s.rewrite_suffix
                .as_deref()
                .is_some_and(|sfx| crate::rewrite::is_under(&host, sfx))
        }) {
            return Some(i);
        }
        self.catch_all
    }

    /// The name the game's HTTP stack should use in place of `host`, when the
    /// entry that owns `host` has a `rewrite_suffix`. `None` for any other
    /// name, an address, and a name already under the suffix.
    pub fn rewrite_for(&self, host: &str) -> Option<String> {
        let host = normalize(host);
        if host.parse::<Ipv4Addr>().is_ok() {
            return None;
        }
        let suffix = self.servers[self.server_for(&host)?]
            .rewrite_suffix
            .as_deref()?;
        (!crate::rewrite::is_under(&host, suffix)).then(|| crate::rewrite::rewrite(&host, suffix))
    }

    pub fn rewrites_names(&self) -> bool {
        self.servers.iter().any(|s| s.rewrite_suffix.is_some())
    }

    /// Decide what to do with one lookup.
    pub fn resolve(&self, host: &str) -> &Action {
        match self.server_for(host) {
            Some(i) => &self.servers[i].to,
            None => &self.default,
        }
    }

    /// What to do about HTTPS to `host`.
    ///
    /// A request can name its server by address as well as by name: PES 2013's
    /// login URLs carry the server's address literally. So an address that is
    /// an entry's `to`, or is listed among its hosts, gets that entry's
    /// treatment.
    pub fn tls_for(&self, host: &str) -> Tls {
        if let Some(i) = self.server_for(host) {
            return self.servers[i].tls;
        }
        let Ok(ip) = normalize(host).parse::<Ipv4Addr>() else {
            return Tls::Check;
        };
        self.servers
            .iter()
            .find(|s| s.addresses.contains(&ip))
            .map_or(Tls::Check, |s| s.tls)
    }

    pub fn moves_ports(&self) -> bool {
        self.servers.iter().any(|s| !s.ports.is_empty())
    }

    pub fn changes_tls(&self) -> bool {
        self.servers.iter().any(|s| s.tls != Tls::Check)
    }
}

/// Lowercase, and drop the root label a resolver API may pass through.
fn normalize(host: &str) -> String {
    host.trim_end_matches('.').to_ascii_lowercase()
}

/// The file name a full path ends in, for comparing against an entry's
/// `exe` list.
///
/// Handles both separators, not just `\`, so this is testable off Windows
/// with an ordinary path; a path `GetModuleFileNameA` actually returns always
/// uses `\`.
pub fn exe_basename(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_steam_secret_is_read_and_empty_means_none() {
        // The environment overrides the file, so the test only asserts what
        // holds when it is unset.
        if std::env::var_os("DNSHOOK_STEAM_SECRET").is_some() {
            return;
        }
        assert_eq!(
            policy("steam_secret = \"abc\"\n").steam_secret.as_deref(),
            Some("abc")
        );
        assert_eq!(policy("steam_secret = \"\"\n").steam_secret, None);
        assert_eq!(policy("").steam_secret, None);
    }

    fn policy(text: &str) -> Policy {
        Policy::parse(text).expect("config should parse")
    }

    fn one(hosts: &str, rest: &str) -> String {
        format!("[[server]]\nhosts = [{hosts}]\n{rest}\n")
    }

    #[test]
    fn a_memory_write_applies_only_to_its_executable() {
        let text = "[[memory_write]]\nexe = \"pes2014.exe\"\npointer = 0x2101e98\noffset = 0x3c\nbytes = [1,1,1,1,1]\nverify_address = 0x851010\nverify = \"558bec\"\n";
        let other = Policy::parse_for_exe(text, Some("pes2013.exe")).unwrap();
        assert!(other.memory_writes.is_empty());
        let none = Policy::parse_for_exe(text, None).unwrap();
        assert!(none.memory_writes.is_empty());
        let same = Policy::parse_for_exe(text, Some("PES2014.EXE")).unwrap();
        assert_eq!(same.memory_writes.len(), 1);
        assert!(Policy::parse_for_exe(&text.replace("0x3c", "\"x\""), None).is_err());
    }

    #[test]
    fn rewrite_suffix_maps_listed_and_wildcard_names_to_one_label() {
        let p = policy(&one(
            r#""pes13-pc-gate.winning-eleven.net", "*.konamionline.com""#,
            "to = \"10.0.0.1\"\nrewrite_suffix = \"Revo.Example.com.\"",
        ));
        assert_eq!(
            p.rewrite_for("pes13-pc-gate.winning-eleven.net").as_deref(),
            Some("pes13-pc-gate-winning-eleven-net.revo.example.com")
        );
        assert_eq!(
            p.rewrite_for("ntl.konamionline.com").as_deref(),
            Some("ntl-konamionline-com.revo.example.com")
        );
        assert_eq!(p.rewrite_for("steamcommunity.com"), None);
        assert_eq!(p.rewrite_for("10.0.0.1"), None);
        assert_eq!(
            p.rewrite_for("pes13-pc-gate-winning-eleven-net.revo.example.com"),
            None
        );
        // The rewritten name is the entry's: its lookups follow `to`.
        assert_eq!(
            p.resolve("pes13-pc-gate-winning-eleven-net.revo.example.com"),
            &Action::Redirect(Ipv4Addr::new(10, 0, 0, 1))
        );
        assert_eq!(
            p.tls_for("ntl-konamionline-com.revo.example.com"),
            Tls::Check
        );
        assert!(p.rewrites_names());
        assert_eq!(
            policy(&one(r#""a.example""#, "")).rewrite_for("a.example"),
            None
        );
    }

    #[test]
    fn a_rewritten_entry_rejects_strip_and_skip_verify() {
        for tls in ["strip", "skip-verify"] {
            let err = Policy::parse(&one(
                r#""a.example""#,
                &format!("tls = \"{tls}\"\nrewrite_suffix = \"revo.example.com\""),
            ))
            .unwrap_err();
            assert!(
                err.contains("rewrite_suffix") && err.contains("a.example"),
                "{err}"
            );
        }
        assert!(Policy::parse(&one(
            r#""a.example""#,
            "tls = \"check\"\nrewrite_suffix = \"revo.example.com\""
        ))
        .is_ok());
    }

    #[test]
    fn a_bad_suffix_or_a_bare_star_is_rejected() {
        assert!(Policy::parse(&one(r#""a.example""#, "rewrite_suffix = \"nodots\"")).is_err());
        assert!(Policy::parse(&one(r#""*""#, "rewrite_suffix = \"revo.example.com\"")).is_err());
    }

    #[test]
    fn exact_match_ignores_case_and_trailing_dot() {
        let p = policy(&one(
            r#""pes21-x64-gate.cs.konami.net""#,
            r#"to = "127.0.0.1""#,
        ));
        let expected = &Action::Redirect(Ipv4Addr::new(127, 0, 0, 1));
        assert_eq!(p.resolve("pes21-x64-gate.cs.konami.net"), expected);
        assert_eq!(p.resolve("PES21-X64-GATE.CS.KONAMI.NET"), expected);
        assert_eq!(p.resolve("pes21-x64-gate.cs.konami.net."), expected);
    }

    #[test]
    fn every_name_in_an_entry_goes_to_the_same_place() {
        let p = policy(&one(
            r#""gate.example", "stun.example""#,
            r#"to = "10.0.0.1""#,
        ));
        assert_eq!(p.resolve("gate.example"), p.resolve("stun.example"));
        assert_eq!(p.server_for("gate.example"), Some(0));
    }

    #[test]
    fn unmatched_names_fall_through_to_the_default() {
        let p = policy(&format!(
            "default = \"system\"\n{}",
            one(r#""a.example.com""#, r#"to = "10.0.0.1""#)
        ));
        assert_eq!(p.resolve("steamcommunity.com"), &Action::System);
        assert_eq!(p.server_for("steamcommunity.com"), None);
    }

    #[test]
    fn an_entry_with_no_to_leaves_resolution_alone() {
        let p = policy(&one(r#""a.example""#, r#"tls = "strip""#));
        assert_eq!(p.resolve("a.example"), &Action::System);
        assert_eq!(p.tls_for("a.example"), Tls::Strip);
    }

    #[test]
    fn wildcard_matches_subdomains_but_not_the_bare_name() {
        let p = policy(&one(r#""*.konami.net""#, r#"to = "block""#));
        assert_eq!(p.resolve("ntl.service.konami.net"), &Action::Block);
        assert_eq!(p.resolve("konami.net"), &Action::System);
    }

    #[test]
    fn the_most_specific_wildcard_wins_regardless_of_file_order() {
        let p = policy(&format!(
            "{}{}",
            one(r#""*.konami.net""#, r#"to = "block""#),
            one(r#""*.cs.konami.net""#, r#"to = "127.0.0.1""#),
        ));
        assert_eq!(
            p.resolve("pes21-x64-gate.cs.konami.net"),
            &Action::Redirect(Ipv4Addr::new(127, 0, 0, 1))
        );
        assert_eq!(p.resolve("ntl.service.konami.net"), &Action::Block);
    }

    #[test]
    fn an_exact_name_beats_any_wildcard() {
        let p = policy(&format!(
            "{}{}",
            one(r#""*.cs.konami.net""#, r#"to = "block""#),
            one(r#""pes21-x64-stun.cs.konami.net""#, r#"to = "system""#),
        ));
        assert_eq!(p.resolve("pes21-x64-stun.cs.konami.net"), &Action::System);
        assert_eq!(p.resolve("pes21-x64-gate.cs.konami.net"), &Action::Block);
    }

    #[test]
    fn a_bare_star_catches_everything_else() {
        let p = policy(&format!(
            "default = \"system\"\n{}{}",
            one(r#""*""#, r#"to = "block""#),
            one(r#""keep.example.com""#, r#"to = "system""#),
        ));
        assert_eq!(p.resolve("keep.example.com"), &Action::System);
        assert_eq!(p.resolve("anything.else"), &Action::Block);
    }

    /// Two entries claiming one name would leave the outcome to file order,
    /// which is a decision nobody made.
    #[test]
    fn a_name_in_two_entries_is_rejected_with_both() {
        let err = Policy::parse(&format!(
            "{}{}",
            one(r#""a.example", "shared.example""#, r#"to = "10.0.0.1""#),
            one(r#""b.example", "Shared.Example""#, r#"to = "10.0.0.2""#),
        ))
        .unwrap_err();
        assert!(
            err.contains("shared.example")
                && err.contains("a.example")
                && err.contains("b.example"),
            "{err}"
        );
    }

    #[test]
    fn a_bad_address_is_rejected_at_load_rather_than_at_lookup() {
        let err = Policy::parse(&one(r#""a.example.com""#, r#"to = "127.0.0.256""#)).unwrap_err();
        assert!(
            err.contains("a.example.com"),
            "error should name the entry: {err}"
        );
    }

    #[test]
    fn an_empty_config_is_valid_and_changes_nothing() {
        let p = policy("");
        assert_eq!(p.resolve("pes21-x64-gate.cs.konami.net"), &Action::System);
        assert_eq!(p.tls_for("pes21-x64-gate.cs.konami.net"), Tls::Check);
        assert!(!p.moves_ports() && !p.changes_tls());
        assert_eq!(p.log, "pes-dnshook.log");
        assert_eq!(p.mode, Mode::Watch);
    }

    #[test]
    fn a_hostname_target_is_kept_as_a_name_and_lowercased() {
        let p = policy(&one(r#""a.example.com""#, r#"to = "Lobby.Example.ORG""#));
        assert_eq!(
            p.resolve("a.example.com"),
            &Action::RedirectHost("lobby.example.org".to_string())
        );
        assert!(
            p.servers[0].addresses.is_empty(),
            "a name's addresses are learned when it is looked up"
        );
    }

    #[test]
    fn a_numeric_typo_in_a_target_is_still_an_error() {
        // Every label numeric means an address was intended, so this must not
        // quietly become a hostname nothing will ever resolve.
        let err = Policy::parse(&one(r#""a.example.com""#, r#"to = "10.0.0""#)).unwrap_err();
        assert!(
            err.contains("10.0.0"),
            "error should name the target: {err}"
        );
    }

    #[test]
    fn a_target_that_is_neither_an_address_nor_a_name_is_rejected() {
        for bad in ["not a host", "-leading.dash.com", "trailing-.com", ""] {
            let text = one(r#""a.example.com""#, &format!("to = \"{bad}\""));
            assert!(
                Policy::parse(&text).is_err(),
                "`{bad}` should not be accepted as a target"
            );
        }
    }

    #[test]
    fn a_bad_host_pattern_or_tls_value_is_rejected() {
        assert!(Policy::parse(&one(r#""a.*.example""#, "")).is_err());
        assert!(Policy::parse(&one(r#""a.example""#, r#"tls = "sometimes""#)).is_err());
        assert!(Policy::parse("[[server]]\nhosts = []\n").is_err());
    }

    /// The server's own address carries its TLS treatment, because a program
    /// may put the address in a URL instead of a name.
    #[test]
    fn tls_applies_to_the_names_and_to_the_address_they_go_to() {
        let p = policy(&format!(
            "{}{}",
            one(
                r#""gate.example""#,
                "to = \"192.168.0.149\"\ntls = \"strip\""
            ),
            one(r#""other.example", "203.0.113.9""#, "tls = \"skip-verify\""),
        ));
        assert_eq!(p.tls_for("gate.example"), Tls::Strip);
        assert_eq!(p.tls_for("192.168.0.149"), Tls::Strip);
        assert_eq!(p.tls_for("203.0.113.9"), Tls::SkipVerify);
        assert_eq!(p.tls_for("10.9.9.9"), Tls::Check);
        assert!(p.changes_tls());
    }

    #[test]
    fn ports_belong_to_their_entry() {
        let p = policy(&one(
            r#""gate.example""#,
            "to = \"203.0.113.7\"\nports = { 10881 = 20881 }",
        ));
        assert!(p.moves_ports());
        assert_eq!(p.servers[0].addresses, vec![Ipv4Addr::new(203, 0, 113, 7)]);
        assert_eq!(p.servers[0].ports.outbound(10881), Some(20881));
    }

    #[test]
    fn the_mode_is_read_and_checked() {
        assert_eq!(policy("mode = \"off\"").mode, Mode::Off);
        assert_eq!(policy("mode = \"once\"").mode, Mode::Once);
        let err = Policy::parse("mode = \"sometimes\"").unwrap_err();
        assert!(
            err.contains("sometimes"),
            "error should name the value: {err}"
        );
    }

    // --- `exe` filtering -----------------------------------------------

    #[test]
    fn loads_apply_to_their_own_executable_in_order() {
        let text = r#"
[[load]]
dll = "fl27-online.dll"
exe = ["FL_2027.exe"]

[[load]]
dll = "every-title.dll"
"#;
        let p = Policy::parse_for_exe(text, Some(r"Z:\games\fl27\fl_2027.exe")).unwrap();
        assert_eq!(p.load, vec!["fl27-online.dll", "every-title.dll"]);
        let other = Policy::parse_for_exe(text, Some("PES2021.exe")).unwrap();
        assert_eq!(other.load, vec!["every-title.dll"]);
        assert!(Policy::parse("[[load]]\ndll = \"\"\n").is_err());
    }

    #[test]
    fn patches_and_import_tables_apply_to_their_own_executable() {
        let text = r#"
[[patch]]
address = "0xa8a654"
expect = "6a10"
bytes = "6a00"
exe = ["PES2008.exe"]

[[import_table]]
range = "0xcda000-0xcda800"
exe = ["PES2008.exe"]
"#;
        let p = Policy::parse_for_exe(text, Some(r"Z:\games\pes2008.EXE")).unwrap();
        assert_eq!(p.patches.len(), 1);
        assert_eq!(p.patches[0].address, 0xa8a654);
        assert_eq!(p.import_tables, vec![(0xcda000, 0xcda800)]);
        let other = Policy::parse_for_exe(text, Some("pes2009.exe")).unwrap();
        assert!(other.patches.is_empty() && other.import_tables.is_empty());
        assert!(Policy::parse("[[import_table]]\nrange = \"0xcda800-0xcda000\"\n").is_err());
    }

    #[test]
    fn exe_basename_handles_both_separators_and_is_case_preserving() {
        assert_eq!(exe_basename(r"C:\Games\PES2017\PES2017.exe"), "PES2017.exe");
        assert_eq!(exe_basename("/games/pes2013/pes2013.exe"), "pes2013.exe");
        assert_eq!(exe_basename("bare.exe"), "bare.exe");
    }

    #[test]
    fn an_entry_with_no_exe_list_applies_regardless_of_the_running_process() {
        let text = one(r#""a.example""#, r#"to = "10.0.0.1""#);
        assert!(
            Policy::parse_for_exe(&text, Some("anything.exe"))
                .unwrap()
                .servers
                .len()
                == 1
        );
        assert!(Policy::parse_for_exe(&text, None).unwrap().servers.len() == 1);
    }

    #[test]
    fn an_exe_scoped_entry_applies_only_to_a_matching_process_and_is_case_insensitive() {
        let text = one(
            r#""a.example""#,
            "to = \"10.0.0.1\"\nexe = [\"PES2017.exe\"]",
        );
        assert_eq!(
            Policy::parse_for_exe(&text, Some("PES2017.exe"))
                .unwrap()
                .servers
                .len(),
            1
        );
        assert_eq!(
            Policy::parse_for_exe(&text, Some("pes2017.exe"))
                .unwrap()
                .servers
                .len(),
            1
        );
        assert_eq!(
            Policy::parse_for_exe(&text, Some("PES2021.exe"))
                .unwrap()
                .servers
                .len(),
            0
        );
    }

    #[test]
    fn an_unknown_running_process_drops_every_exe_scoped_entry() {
        let text = one(
            r#""a.example""#,
            "to = \"10.0.0.1\"\nexe = [\"PES2017.exe\"]",
        );
        assert_eq!(Policy::parse_for_exe(&text, None).unwrap().servers.len(), 0);
    }

    /// The scenario `exe` exists for: PES6 and WE2007 both hardcode the same
    /// gate hostname, so a combined file installed beside both executables
    /// needs one entry per game with a different port move, and only `exe`
    /// tells them apart.
    #[test]
    fn the_same_host_may_appear_in_two_entries_with_disjoint_exe_filters() {
        let text = format!(
            "{}{}",
            one(
                r#""pes6gate-ec.winning-eleven.net""#,
                "to = \"10.0.0.1\"\nexe = [\"PES6.exe\"]"
            ),
            one(
                r#""pes6gate-ec.winning-eleven.net""#,
                "to = \"10.0.0.1\"\nports = { 10881 = 20881 }\nexe = [\"WE2007.exe\"]",
            ),
        );
        // With no running process to check against, both exe-scoped entries
        // are dropped (the safe default), but the file itself is valid: two
        // entries naming the same host is only ever an error when both are
        // actually in force at once.
        Policy::parse(&text).expect("both entries parse without a duplicate-host error");

        let pes6 = Policy::parse_for_exe(&text, Some("PES6.exe")).unwrap();
        assert_eq!(pes6.servers.len(), 1);
        assert!(!pes6.moves_ports());

        let we2007 = Policy::parse_for_exe(&text, Some("WE2007.exe")).unwrap();
        assert_eq!(we2007.servers.len(), 1);
        assert!(we2007.moves_ports());
    }

    /// A malformed entry is still an error even when it would be filtered
    /// out for the running process - a typo must not hide behind a filter
    /// that happens not to match today.
    #[test]
    fn a_bad_exe_scoped_entry_is_still_a_parse_error() {
        let text = one(
            r#""a.example""#,
            "to = \"999.999.999.999\"\nexe = [\"other.exe\"]",
        );
        assert!(Policy::parse_for_exe(&text, Some("running.exe")).is_err());
    }
}

#[cfg(test)]
mod misplaced_key_tests {
    use super::Policy;

    /// A top-level key written below the first `[[server]]` is an entry key
    /// as far as TOML is concerned. Accepting it silently would leave the
    /// setting off with nothing to say so, which is the failure this project
    /// keeps paying for elsewhere.
    #[test]
    fn a_setting_written_under_an_entry_is_an_error_rather_than_ignored() {
        let text = concat!(
            "log = \"x.log\"\ndefault = \"system\"\n\n",
            "[[server]]\nhosts = [\"a.example\"]\nto = \"system\"\n",
            "pretend_date = \"2018-05-01\"\n",
        );
        let err = Policy::parse(text).expect_err("a misplaced key must be rejected");
        assert!(
            err.contains("pretend_date"),
            "the error should name the key, got {err:?}"
        );
    }

    /// The registry is not about a server, so it is a section of its own.
    #[test]
    fn registry_settings_are_read() {
        let text = concat!(
            "[[registry]]\nkey = 'HKLM\\SOFTWARE\\KONAMI\\PES6'\n",
            "[registry.values]\ncode = \"SERIAL\"\n",
        );
        let p = Policy::parse(text).expect("parses");
        let key = crate::registry::normalize_key("HKLM\\SOFTWARE\\KONAMI\\PES6").unwrap();
        assert_eq!(
            p.registry.value(&key, "code"),
            Some(&crate::registry::RegValue::Sz("SERIAL".into()))
        );
    }

    /// The example an operator copies has to load, or the hook it ships with
    /// does nothing and says so only in a log nobody has opened yet.
    #[test]
    fn the_shipped_example_config_parses() {
        let p = Policy::parse(include_str!("../pes-dnshook.toml")).expect("the example parses");
        assert!(!p.servers.is_empty());
        assert!(p.registry.is_empty());
    }

    /// PES4's example loads as shipped, with pairing off, and with its
    /// `[pes4]` table uncommented, with pairing on for `PES4.exe` only.
    #[test]
    fn the_pes4_example_config_parses_with_and_without_pairing() {
        let shipped = include_str!("../../pes4/pes-dnshook.toml.example");
        let p = Policy::parse_for_exe(shipped, Some("PES4.exe")).expect("the PES4 example parses");
        assert!(p.pes4.is_none());
        assert!(!p.registry.is_empty());

        let (head, tail) = shipped.split_at(
            shipped
                .find("# [pes4]")
                .expect("the example has a [pes4] table"),
        );
        let on: String = tail
            .lines()
            .map(|l| l.strip_prefix("# ").unwrap_or(l))
            .collect::<Vec<_>>()
            .join("\n");
        let text = format!("{head}{on}\n");
        let p =
            Policy::parse_for_exe(&text, Some("PES4.exe")).expect("the uncommented table parses");
        let pes4 = p.pes4.expect("pairing is on for PES4.exe");
        assert_eq!(pes4.game_port, 5739);
        assert_eq!(pes4.server, Some("203.0.113.7:15739".parse().unwrap()));
        assert_eq!(
            pes4.seat.expect("the example names a seat").path,
            "/pes4/seat/917309"
        );
        assert!(Policy::parse_for_exe(&text, Some("settings.exe"))
            .unwrap()
            .pes4
            .is_none());
    }

    #[test]
    fn a_bind_address_parses_and_a_bad_one_is_refused() {
        let ok = Policy::parse("bind_ip = \"127.0.0.3\"\n").unwrap();
        assert_eq!(ok.bind_ip, Some(std::net::Ipv4Addr::new(127, 0, 0, 3)));
        assert!(Policy::parse("").unwrap().bind_ip.is_none());
        assert!(Policy::parse("bind_ip = \"nope\"\n").is_err());
    }

    #[test]
    fn the_same_key_at_the_top_level_is_accepted() {
        let text = concat!(
            "log = \"x.log\"\ndefault = \"system\"\npretend_date = \"2018-05-01\"\n\n",
            "[[server]]\nhosts = [\"a.example\"]\n",
        );
        let policy = Policy::parse(text).expect("a top-level key parses");
        assert_eq!(policy.pretend_date, "2018-05-01");
    }
}

/// Whether the loaded policy asked for exit stacks.
///
/// Read through a global because the hook table is built before any handle to
/// the policy is available, the same way the clock switch is read.
pub fn log_exits() -> bool {
    LOG_EXITS.load(core::sync::atomic::Ordering::Acquire)
}

pub(crate) static LOG_EXITS: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);
