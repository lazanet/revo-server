//! Generating the combined `pes-dnshook.toml` the account panel's per-game
//! downloads (`crate::game_files`) ship beside every game this deployment
//! serves.
//!
//! `tools/dnshook`'s own config parser (`pes_dnshook::config::Policy::parse`)
//! is the ground truth for what a valid file looks like; this module writes
//! text by hand rather than building `Policy`'s own types and letting `serde`
//! serialize them, because the hook has no `Serialize` impl of its own and
//! adding one just for this would be scope creep on a crate that ships inside
//! a game process. This module's own tests parse what it produces with the
//! hook's real parser, so a drift between the two shows up as a test failure
//! rather than a support request.

use std::collections::BTreeMap;

use pes_proto::Title;

use crate::config::{self, Config};

/// The client's default asset-service port, shared by every key-value era
/// title's out-of-band HTTP fetches. **Chosen** to match
/// `Config::asset_port`'s own default: nothing in this project has read a
/// PES 2013 client's own copy of this value out of its binary, only PES
/// 2017/2021's, which are told the port dynamically
/// (`CMD_GET_URLLIST`) and so do not need it hardcoded at all. See
/// `docs/setup.md`'s own worked example, which this mirrors.
const DEFAULT_ASSET_PORT: u16 = 5000;

/// Where a client's HTTPS requests go unless moved.
const HTTPS_PORT: u16 = 443;

/// Hostnames a title's client resolves for its gate and any other fixed
/// service it dials by name, or `None` when it has none.
///
/// PES5, WE9 and WE9LE let a player type a Direct IP address, but the client
/// still resolves names: the gate and web hosts below and the STUN host of its
/// network connection test (see [`stun_hosts`]). Without a redirect the
/// connection test stops on "Unable to locate server for network connection
/// test" (**observed**, a downloaded PES5 zip that had only the registry
/// block). The names are those a PES5 client was **observed** resolving
/// (`pes5gate-ec`, `pes5web`, `we9stun`) plus the hosts of the community
/// patch it ran with; WE9 and WE9 LE share PES5's code and are **inferred**
/// to resolve the same names. Their gate port needs no move: the server hands
/// out every other port in its own reply.
fn gate_hosts(title: Title) -> Option<&'static [&'static str]> {
    match title {
        // Observed: `crates/pes-proto/src/lib.rs`'s `ports::GATE_PES6` doc.
        Title::Pes6 | Title::We2007 => Some(&["pes6gate-ec.winning-eleven.net"]),
        // Observed: the hostnames a recorded session's launcher writes into
        // the hosts file, the game server's and the web service's. See
        // `docs/coverage.md` section 1.
        // READ: the only host name PES 2008 resolves for its game server
        // (`PES2008.exe` 0xb193a2). Its web host is opened in the system
        // browser, not by the game (0xbb5810), so it needs no redirect.
        Title::Pes2008 => Some(&[
            "pes7pcgate-e.winning-eleven.net",
            "pes2008web.winning-eleven.net",
        ]),
        Title::Pes2009 => Some(&[
            "pes09pcgate-e.winning-eleven.net",
            "pes2009web.winning-eleven.net",
        ]),
        // READ: every host name in `pes2010.exe`, as `tools/pes2010/pes-dnshook.toml.example`
        // lists them. The game server host is the first; which of the two gate
        // names it dials is not read, so both are redirected.
        Title::Pes2010 => Some(&[
            "pes10pcgate-e.winning-eleven.net",
            "pes09pcgate-e.winning-eleven.net",
            "pes2010web.winning-eleven.net",
            "id.konami.net",
            "info.service.konamionline.com",
        ]),
        // READ: `pes2011.exe` and `pes2012.exe` (`tools/pes2011/` and
        // `tools/pes2012/`, `pes-dnshook.toml.example`).
        Title::Pes2011 => Some(&[
            "pes11pcgate-e.winning-eleven.net",
            "id.konami.net",
            "info.service.konamionline.com",
        ]),
        Title::Pes2012 => Some(&[
            "pes12pcgate-e.winning-eleven.net",
            "id.konami.net",
            "info.service.konamionline.com",
        ]),
        // Observed: `docs/setup.md` section b, and `docs/pes2013-bringup.md`.
        Title::Pes2013 => Some(&[
            "pes13-pc-gate.winning-eleven.net",
            "ntl.konamionline.com",
            "info.service.konamionline.com",
        ]),
        // READ from the dump (`docs/pes2014-bringup.md`): the gate and info
        // URL sit in one record beside the STUN host, 0x1bf0dec-0x1bf0e44.
        Title::Pes2014 => Some(&[
            "pes14-pc-gate.winning-eleven.net",
            "ntl.konamionline.com",
            "info.service.konamionline.com",
        ]),
        // OBSERVED on a retail client (`docs/pes2015-2016-bringup.md`): the
        // gate host after the STUN host, and the GateInfo host on port 80.
        Title::Pes2015 => Some(&[
            "pes15-pc-gate.winning-eleven.net",
            "ntl.konamionline.com",
            "info.service.konamionline.com",
        ]),
        Title::Pes2016 => Some(&[
            "pes16-pc-gate.winning-eleven.net",
            "ntl.konamionline.com",
            "info.service.konamionline.com",
        ]),
        // Observed: `corpus/pes2017/reference/gate-session.txt`.
        Title::Pes2017 => Some(&["pes17-pc-gate.cs.konami.net"]),
        // Read out of the installed executable's strings; INFERRED to be the
        // gate by analogy with PES 2017's name. See `docs/pes2018-bringup.md`.
        Title::Pes2018 => Some(&["pes18-pc-gate.cs.konami.net"]),
        // READ from the dump (`docs/pes2019-bringup.md`): the gate host at
        // 0x14244d1f0; the same host also serves `get_stun_addr.php` over HTTP.
        Title::Pes2019 => Some(&["pes19-x64-gate.cs.konami.net"]),
        // READ from the dump (`docs/pes2020-bringup.md`): the gate host at
        // 0x142829b68, also the host of `get_stun_addr.php`.
        Title::Pes2020 => Some(&["pes20-x64-gate.cs.konami.net"]),
        // Observed: `docs/titles.md`'s redirected-hostname table.
        Title::Pes2021 => Some(&["pes21-x64-gate.cs.konami.net"]),
        Title::Pes5 | Title::We9 | Title::We9Le => Some(&[
            "pes5gate-ec.winning-eleven.net",
            "pes5web.winning-eleven.net",
            "pes5-club.pesgame.net",
            "pesgame.net",
        ]),
        _ => None,
    }
}

/// This title's STUN hostname(s), folded into its own `[[server]]` block
/// rather than a shared one, since each generated entry names one title only.
/// Empty where no STUN host is established for a title.
fn stun_hosts(title: Title) -> &'static [&'static str] {
    match title {
        // Observed: `crates/pes-stun/src/lib.rs`'s per-title table.
        // Observed: a PES6 client (the Shollym 2013 JSL patch's executable)
        // looks this up for its network connection test before the gate, and
        // stops on "Unable to locate server for network connection test" when
        // it does not resolve (2026-09-29). WE2007 shares PES6's executable
        // code, so is inferred to do the same.
        // The community patch PES5 ran with also looks up a public STUN host
        // (observed).
        Title::Pes5 => &["we9stun.winning-eleven.net", "stun.stunprotocol.org"],
        Title::We9 | Title::We9Le => &["we9stun.winning-eleven.net"],
        Title::Pes6 | Title::We2007 => &["we9stun.winning-eleven.net"],
        // READ for PES 2008 (`PES2008.exe` 0x82ad49, its network test).
        Title::Pes2008 | Title::Pes2009 | Title::Pes2010 => &["pes7stun-e.winning-eleven.net"],
        // READ: the -e, -u and -j variants and the bare name (the example
        // configs under `tools/pes2011/` and `tools/pes2012/`).
        Title::Pes2011 | Title::Pes2012 => &[
            "pes7stun-e.winning-eleven.net",
            "pes7stun-u.winning-eleven.net",
            "pes7stun-j.winning-eleven.net",
            "pes7stun.winning-eleven.net",
        ],
        Title::Pes2013 => &["pes13pcstun-e.winning-eleven.net"],
        // READ from the dump, 0x1bf0e44.
        Title::Pes2014 => &["pes14pcstun-e.winning-eleven.net"],
        // OBSERVED: the first lookup at boot.
        Title::Pes2015 => &["pes15pcstun.winning-eleven.net"],
        Title::Pes2016 => &["pes16pcstun.winning-eleven.net"],
        Title::Pes2017 => &["pes17-pc-stun.cs.konami.net"],
        Title::Pes2018 => &["pes18-pc-stun.cs.konami.net"],
        // READ from the dump, 0x14244d240.
        Title::Pes2019 => &["pes19-x64-stun.cs.konami.net"],
        // READ from the dump, 0x142829bb8.
        Title::Pes2020 => &["pes20-x64-stun.cs.konami.net"],
        Title::Pes2021 => &[
            "pes21-x64-stun.cs.konami.net",
            "pesam.stun.service.konami.net",
        ],
        _ => &[],
    }
}

/// Only the gate, and (for the key-value era) the shared HTTP discovery and
/// asset ports, are hardcoded in a client; every other role is told to it
/// dynamically by this server's own gate reply, so only these need a move.
/// See `pes_proto::title::TitleSpec::gate_port`'s own doc.
fn compute_ports(
    entry: &config::TitleConfig,
    title: Title,
    spec: &pes_proto::title::TitleSpec,
) -> BTreeMap<u16, u16> {
    let mut ports: BTreeMap<u16, u16> = BTreeMap::new();
    for role in spec.roles {
        if let Some(own) = entry.own_ports.get(role.as_str()) {
            if let Some(default) = config::default_port(title, *role) {
                ports.insert(default, *own);
            }
        }
    }
    if let Some(own) = entry.own_ports.get("http") {
        ports.insert(config::DEFAULT_HTTP_PORT, *own);
    }
    // PES 2009 fetches its web list's pages over HTTPS as well as HTTP, and
    // the hook strips the TLS, so 443 reaches a plain listener of its own.
    if let Some(own) = entry
        .own_ports
        .get("https")
        .filter(|_| title == Title::Pes2009)
    {
        ports.insert(HTTPS_PORT, *own);
    }
    if let Some(own) = entry.own_ports.get("asset") {
        ports.insert(DEFAULT_ASSET_PORT, *own);
    }
    ports
}

/// Whether the hook strips TLS for `title`: its login and web requests are
/// HTTPS and this server answers them as plain HTTP.
pub(crate) fn strips_tls(title: Title) -> bool {
    matches!(
        title,
        Title::Pes2009
            | Title::Pes2010
            | Title::Pes2011
            | Title::Pes2012
            | Title::Pes2013
            | Title::Pes2014
    )
}

/// What the hook does for one title: the host names it redirects, the ports
/// it moves (client port to this server's).
pub(crate) struct HookPlan {
    pub hosts: Vec<&'static str>,
    pub ports: BTreeMap<u16, u16>,
}

/// The plan for `title`, or `None` for a title with no server host name.
pub(crate) fn hook_plan(config: &Config, title: Title) -> Option<HookPlan> {
    let mut hosts: Vec<&'static str> = gate_hosts(title)?.to_vec();
    let spec = title.spec();
    let unconfigured = config::TitleConfig {
        title: title.as_str().into(),
        ports: BTreeMap::new(),
        own_ports: BTreeMap::new(),
        lobbies: Vec::new(),
        serve_server_list: false,
        gate_default: false,
        enabled: true,
    };
    let entry = config
        .titles
        .iter()
        .find(|t| Title::from_str(&t.title) == Some(title))
        .unwrap_or(&unconfigured);
    if config.stun_port != 0 {
        hosts.extend_from_slice(stun_hosts(title));
    }
    let mut ports = compute_ports(entry, title, &spec);
    // The fixed-binary titles' in-game browser opens the ranking and group
    // pages at a URL with no port (see `Config::web_browser_base`), which
    // is port 80; the panel listens on its own. A title with a web service
    // of its own on 80 (PES 2009's `http`) keeps it: its web host serves
    // `auth.php` and the EULA texts, which the panel does not.
    // `browser_port = 80` says a reverse proxy already answers the browser's
    // port 80, so there is nothing to move.
    if spec.era == pes_proto::title::Era::FixedBinary
        && config.web.port != 0
        && config.web.port != 80
        && config.web.browser_port != 80
    {
        let target = match config.web.browser_port {
            0 => config.web.port,
            own => own,
        };
        ports.entry(80).or_insert(target);
    }
    Some(HookPlan { hosts, ports })
}

/// What an entry's `to` names: the deployment's host name where one is known,
/// else its address.
///
/// The hook learns a name's addresses only when the game looks up one of the
/// entry's hosts, and only for an entry that moves ports. An entry that
/// strips TLS with no port moves would never learn them, and PES 2013's
/// login URLs name the server by its literal address (observed, see
/// `Tls` handling in the hook's `tls_for`), so such an entry keeps the
/// address. Entries that move ports use the name: the game finds the server
/// by a looked-up host name first, which is when the hook learns the
/// addresses (inferred from the hook's lookup order; no client was run
/// against a name target).
fn hook_target(config: &Config, title: Title, ports: &BTreeMap<u16, u16>) -> String {
    if strips_tls(title) && ports.is_empty() {
        return config.advertise_ip.clone();
    }
    config.advertise_host()
}

/// Write one `[[server]]` entry, scoped with `exe` - see
/// [`combined_dnshook_toml`] for why every entry needs one.
fn write_server_block(
    out: &mut String,
    config: &Config,
    title: Title,
    hostlist: &[&str],
    ports: &BTreeMap<u16, u16>,
    exe: &[&str],
) {
    out.push_str("[[server]]\nhosts = [\n");
    for host in hostlist {
        out.push_str(&format!("    \"{host}\",\n"));
    }
    out.push_str("]\n");
    out.push_str(&format!("to = \"{}\"\n", hook_target(config, title, ports)));
    // A rewritten entry must verify its certificate, so it never strips TLS.
    let rewrite = rewrite_suffix(config);
    if let Some(suffix) = &rewrite {
        out.push_str(&format!("rewrite_suffix = \"{suffix}\"\n"));
    }
    // PES 2013's login fetches are HTTPS; this server speaks plain HTTP on
    // its asset service, so the hook has to strip TLS rather than terminate
    // it. Observed: docs/setup.md section b. PES 2009's `auth.php` is HTTPS
    // too (observed in its web list), and its web service is plain HTTP.
    if strips_tls(title) && rewrite.is_none() {
        out.push_str("tls = \"strip\"\n");
    }
    if !ports.is_empty() {
        let joined = ports
            .iter()
            .map(|(from, to)| format!("{from} = {to}"))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!("ports = {{ {joined} }}\n"));
    }
    if !exe.is_empty() {
        let joined = exe
            .iter()
            .map(|n| format!("\"{n}\""))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!("exe = [{joined}]\n"));
    }
}

/// The configured `[web] rewrite_suffix`, normalized, or `None` when unset or
/// not a valid domain (the config check reports the latter).
pub(crate) fn rewrite_suffix(config: &Config) -> Option<String> {
    let raw = config.web.rewrite_suffix.trim();
    if raw.is_empty() {
        return None;
    }
    pes_dnshook::rewrite::normalize_suffix(raw).ok()
}

/// Rewritten host name to original, for every name the generated hook config
/// redirects. Empty when no `rewrite_suffix` is set. The reverse of the
/// mapping cannot be computed from a name alone, so it is built from the
/// known names.
pub fn rewrite_aliases(config: &Config) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    let Some(suffix) = rewrite_suffix(config) else {
        return out;
    };
    for &title in Title::ALL {
        let Some(plan) = hook_plan(config, title) else {
            continue;
        };
        for host in &plan.hosts {
            out.insert(
                pes_dnshook::rewrite::rewrite(host, &suffix),
                (*host).to_string(),
            );
        }
    }
    out
}

/// Executable file names that scope one title's `[[server]]` entry in
/// [`combined_dnshook_toml`].
///
/// Every entry that generator writes points `to` at this deployment's own
/// address, so two titles served from one process are otherwise
/// indistinguishable to the client hook's port-move logic, which identifies
/// a connection's entry by destination address rather than by hostname (see
/// `tools/dnshook/src/ports.rs`). `exe` keeps an entry active only inside the
/// one process it belongs to, which is also what lets PES6 and WE2007 share
/// `pes6gate-ec.winning-eleven.net` in the same file with different port
/// moves.
///
/// PES 2013, PES 2017 and PES 2021's names are **observed**, read off their
/// own executables throughout this project's tooling (`tools/dnshook/README.md`).
/// PES 2009's is **observed** in the file name
/// a launcher starts, not on an install this project has
/// seen; the hook compares names case-insensitively. PES6 and WE2007's are **inferred**:
/// nothing in this project has read either executable's file name off a real
/// install, only Konami's naming convention for the rest of the family.
pub(crate) fn exe_names(title: Title) -> &'static [&'static str] {
    match title {
        // Observed for PES5 (the hook's log: "running as pes5.exe"); WE9 and
        // WE9 LE are inferred from Konami's naming.
        Title::Pes5 => &["PES5.exe"],
        Title::We9 => &["WE9.exe"],
        Title::We9Le => &["WE9LE.exe"],
        Title::Pes6 => &["PES6.exe"],
        Title::We2007 => &["WE2007.exe"],
        // Observed: the retail install's executable.
        Title::Pes2008 => &["PES2008.exe"],
        Title::Pes2009 => &["pes2009.exe"],
        Title::Pes2010 => &["pes2010.exe"],
        Title::Pes2011 => &["pes2011.exe"],
        Title::Pes2012 => &["pes2012.exe"],
        Title::Pes2013 => &["pes2013.exe"],
        // Observed: the installed executable's name.
        Title::Pes2014 => &["pes2014.exe"],
        // OBSERVED: the executables' names.
        Title::Pes2015 => &["PES2015.exe"],
        Title::Pes2016 => &["PES2016.exe"],
        Title::Pes2017 => &["PES2017.exe"],
        Title::Pes2018 => &["PES2018.exe"],
        Title::Pes2019 => &["PES2019.exe"],
        Title::Pes2020 => &["PES2020.exe"],
        // FL_2027.exe is FL27's, a PES 2021 build (OBSERVED: its executable
        // and its login traffic, docs/fl27-online.md).
        Title::Pes2021 => &["PES2021.exe", "FL_2027.exe"],
        _ => &[],
    }
}

/// Changes the hook makes inside a title's own process, beyond redirecting
/// names, written after its `[[server]]` entry and scoped to its executable.
///
/// PES 2008's retail executable is packed and fills its import table itself,
/// at 0xcda000-0xcda800 (READ from a dump: its `ws2_32` slots are there), so
/// the hook is told where it is or no lookup is redirected (OBSERVED,
/// 2026-10-08: the network test found no server and the hook logged no
/// lookup). And its save-data worker waits on a timer APC that is delivered
/// once, as PES 2009's identical code does (READ: the same `push 0x10` before
/// the worker's start routine, 0xa8a654); the patch makes it poll.
///
/// The game's own registration-code check (0xc9d940) is not patched: the
/// account token written as the registry `code` is a code that check accepts
/// (`pes_identity::pes2008_code_accepted`).
fn client_fixes(title: Title) -> &'static str {
    match title {
        Title::Pes2008 => concat!(
            "[[import_table]]\n",
            "range = \"0xcda000-0xcda800\"\n",
            "exe = [\"PES2008.exe\"]\n",
            "[[patch]]\n",
            "address = \"0xa8a654\"\n",
            "expect = \"6a10\"\n",
            "bytes = \"6a00\"\n",
            "note = \"save-data worker polls instead of waiting on a timer APC\"\n",
            "exe = [\"PES2008.exe\"]\n",
        ),
        // READ (`docs/pes2014-bringup.md`, "Start-up inputs and the flag
        // writer"): the executable has no code that sets the five online-menu
        // bytes at +0x3c of the system object, and the menu hides the online
        // items while they are zero. The verify bytes are the item builder's
        // prologue at 0x851010.
        Title::Pes2014 => concat!(
            "[[memory_write]]\n",
            "exe = \"pes2014.exe\"\n",
            "pointer = 0x2101e98\n",
            "offset = 0x3c\n",
            "bytes = [1, 1, 1, 1, 1]\n",
            "verify_address = 0x851010\n",
            "verify = \"558bec83ec1853568bf1578975f4e8\"\n",
            "note = \"PES 2014 online menu flags\"\n",
        ),
        // OBSERVED 2026-11-03 (FL27, a PES 2021 build, against a deployed
        // server): before the gate the game looks up `ntl.service.konami.net`
        // and `ntlus.service.konami.net` and connects to Konami over HTTPS, and
        // later `info.service.konami.net`. With the names unresolvable (a
        // loopback-only test network) login, the menus and a Quick Match all
        // worked (OBSERVED, the same day), so they are blocked rather than
        // left to reach Konami. The gate can answer `GateInfo.php` and the
        // info path (`crates/pes-service-gate`), but this entry does not
        // redirect the names to it.
        // `ntleu` and `ntljp` are the regional siblings (READ, the PES 2019 and
        // 2020 executables' GateInfo URL lists).
        Title::Pes2021 => concat!(
            "[[server]]\n",
            "hosts = [\n",
            "    \"ntl.service.konami.net\",\n",
            "    \"ntlus.service.konami.net\",\n",
            "    \"ntleu.service.konami.net\",\n",
            "    \"ntljp.service.konami.net\",\n",
            "    \"info.service.konami.net\",\n",
            "]\n",
            "to = \"block\"\n",
            "exe = [\"PES2021.exe\", \"FL_2027.exe\"]\n",
        ),
        _ => "",
    }
}

/// Escape a value for a TOML basic string (`"..."`). CD keys are validated to
/// be 20 characters at the web panel before they reach here but not
/// restricted to a safe charset, so a stray `"` or `\` must not break the
/// generated file.
/// Whether this deployment serves `title` to a client. WE2007 counts as
/// served wherever PES6 is: the server answers its login port beside PES6's
/// without it being configured by name.
pub(crate) fn serves_title(config: &Config, title: Title) -> bool {
    let named = |t: Title| {
        config
            .titles
            .iter()
            .any(|c| Title::from_str(&c.title) == Some(t))
    };
    named(title) || (title == Title::We2007 && named(Title::Pes6) && !config.disabled(title))
}

/// `entry`'s `[[registry]]` entries, with `%CD_KEY%` replaced by the linked
/// key or left in place when none is linked.
fn registry_blocks(entry: &config::CdKeyConfig, cd_key: Option<&str>) -> String {
    let fill = |table: &toml::Table| -> toml::Table {
        table
            .iter()
            .map(|(name, value)| {
                let value = match (value, cd_key) {
                    (toml::Value::String(s), Some(key)) => {
                        toml::Value::String(s.replace("%CD_KEY%", key))
                    }
                    (other, _) => other.clone(),
                };
                (name.clone(), value)
            })
            .collect()
    };
    let mut out = String::new();
    for template in &entry.registry {
        out.push_str(&format!(
            "[[registry]]\nkey = {}\n",
            toml::Value::String(template.key.clone())
        ));
        for (header, table) in [
            ("values", &template.values),
            ("defaults", &template.defaults),
        ] {
            if !table.is_empty() {
                out.push_str(&format!("[registry.{header}]\n"));
                out.push_str(&toml::to_string(&fill(table)).unwrap_or_default());
            }
        }
    }
    out
}

/// Append `section` under a `# <heading>` line, commented out with the reason
/// when it is not in force, so the file shows every game and uncommenting a
/// section is all it takes to use it.
fn push_section(out: &mut String, heading: &str, section: &str, off_because: Option<&str>) {
    match off_because {
        None => out.push_str(&format!("# {heading}\n{section}")),
        Some(reason) => {
            out.push_str(&format!("# {heading}: {reason}\n"));
            for line in section.lines() {
                out.push_str(if line.is_empty() { "#\n" } else { "# " });
                if !line.is_empty() {
                    out.push_str(line);
                    out.push('\n');
                }
            }
        }
    }
    out.push('\n');
}

/// Build the combined `pes-dnshook.toml` the account panel's per-game
/// downloads (`crate::game_files`) ship beside every
/// game: one `[[server]]` entry per configured title that has a hostname to
/// redirect (PES5/WE9/WE9LE get one for their gate, web and STUN names; see
/// [`gate_hosts`]), each scoped with [`exe_names`] so only that title's own
/// executable reads it. `steam_id_for_hook` writes a top-level `steam_id`
/// line (must precede every `[[server]]`, which the hook's own config format
/// requires) so a PES 2017/2021 client reports the Steam id linked to the
/// account downloading this file, rather than whichever account is actually
/// signed into Steam on that machine. `cd_keys` are the account's linked keys
/// as `(game, key)`, written through the deployment's `[[cd_keys]]` templates
/// (see [`write_registry_blocks`]) so the game finds its key with no installer
/// and no administrator account.
#[cfg(test)]
pub fn combined_dnshook_toml(
    config: &Config,
    steam_id_for_hook: Option<u64>,
    cd_keys: &[(String, String)],
) -> String {
    combined_dnshook_toml_signed(config, steam_id_for_hook, None, cd_keys)
}

/// [`combined_dnshook_toml`] with the account's game files secret. With both a
/// Steam id and a secret the hook reports that id and signs its tickets with
/// the secret, so a copy of the game without Steam plays as the linked
/// account. A secret without an id is not written: it would have no identity
/// to sign for.
pub fn combined_dnshook_toml_signed(
    config: &Config,
    steam_id_for_hook: Option<u64>,
    steam_secret: Option<&str>,
    cd_keys: &[(String, String)],
) -> String {
    let mut out = String::new();
    out.push_str("# pes-dnshook.toml - one configuration for every game. Installed\n");
    out.push_str("# identically beside every game's own executable; each server entry\n");
    out.push_str("# applies only to the game named in its `exe`. Sections for games this\n");
    out.push_str("# server does not run, or with no CD key linked, are commented out.\n");
    out.push_str("# Generated by this server's account panel from its own configuration.\n");
    out.push_str("# See docs/setup.md section b for how to install it.\n\n");

    if let Some(id) = steam_id_for_hook {
        out.push_str(&format!("steam_id = \"{id}\"\n"));
        if let Some(secret) = steam_secret {
            out.push_str(&format!("steam_secret = \"{secret}\"\n"));
        }
        out.push('\n');
    }

    // Every game with a hostname to redirect, in release order; the ones this
    // deployment does not serve are written commented out.
    for &title in Title::ALL {
        let Some(plan) = hook_plan(config, title) else {
            continue;
        };
        let (hostlist, ports) = (&plan.hosts, &plan.ports);
        let mut section = String::new();
        write_server_block(
            &mut section,
            config,
            title,
            hostlist,
            ports,
            exe_names(title),
        );
        section.push_str(client_fixes(title));
        let off = (!serves_title(config, title)).then_some("not served by this server");
        push_section(&mut out, title.spec().display, &section, off);
    }

    for entry in &config.cd_keys {
        let key = cd_keys
            .iter()
            .find(|(game, _)| *game == entry.game)
            .map(|(_, key)| key.as_str());
        // A game with no `Title` has no server to serve; its registry answers
        // are all it needs, so they are always in force.
        let served = Title::from_str(&entry.game).is_none_or(|title| serves_title(config, title));
        let off = match (served, key) {
            (false, _) => Some("not served by this server"),
            (true, None) => Some("no CD key linked on the account page"),
            (true, Some(_)) => None,
        };
        push_section(
            &mut out,
            &format!("{} CD key", entry.label),
            &registry_blocks(entry, key),
            off,
        );
    }

    out
}

/// Why `title` needs the DLL even with a hosts file, one phrase per reason.
/// READ from the hook plan and docs/networking.md; no client was run with
/// only a hosts file.
fn dll_reasons(config: &Config, title: Title) -> Vec<&'static str> {
    let mut out = Vec::new();
    if let Some(plan) = hook_plan(config, title) {
        let fixed = title.spec().era == pes_proto::title::Era::FixedBinary;
        if plan.ports.iter().any(|(from, _)| *from != 80 || !fixed) {
            out.push("moved ports");
        }
    }
    if strips_tls(title) && config.asset_port != 80 {
        out.push("TLS");
    }
    if config
        .cd_keys
        .iter()
        .any(|c| c.game == title.as_str() && !c.registry.is_empty())
    {
        out.push("CD key registry");
    }
    if matches!(
        title,
        Title::Pes2015
            | Title::Pes2016
            | Title::Pes2017
            | Title::Pes2018
            | Title::Pes2019
            | Title::Pes2020
            | Title::Pes2021
    ) {
        out.push("non-Steam login");
    }
    out
}

/// The account page's collapsed alternative to the DLL: per served title the
/// hosts-file lines (this server's address then each host name) and which
/// titles need the DLL regardless. Empty where no served title has a host
/// name.
pub(crate) fn hosts_file_section(config: &Config) -> String {
    use std::fmt::Write;
    let ip = config
        .advertise_ip
        .trim()
        .parse::<std::net::IpAddr>()
        .ok()
        .filter(|ip| !ip.is_unspecified())
        .map_or_else(|| "SERVER-ADDRESS".to_string(), |ip| ip.to_string());
    let mut rows = String::new();
    for t in &config.titles {
        let Some(title) = Title::from_str(&t.title) else {
            continue;
        };
        let Some(plan) = hook_plan(config, title).filter(|_| serves_title(config, title)) else {
            continue;
        };
        let lines: String = plan.hosts.iter().map(|h| format!("{ip} {h}\n")).collect();
        let reasons = dll_reasons(config, title);
        let note = if reasons.is_empty() {
            String::new()
        } else {
            format!(
                " <span class=\"muted\">DLL needed anyway: {}</span>",
                reasons.join(", ")
            )
        };
        let _ = write!(
            rows,
            "<h4>{}</h4>{note}<pre>{}</pre>",
            title.spec().display,
            lines.trim_end()
        );
    }
    if rows.is_empty() {
        return String::new();
    }
    format!(
        "<details><summary>Alternative: hosts file (unsupported)</summary>\
         <div class=\"card\"><p class=\"muted\">The DLL is the supported way. A hosts file only \
         redirects names; it cannot move ports, strip TLS, answer the CD key registry or supply a \
         non-Steam login.</p>{rows}</div></details>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(toml: &str) -> Config {
        let mut config = Config::from_toml(toml).expect("valid config");
        config.cd_keys = crate::config::shipped_cd_keys();
        config
    }

    /// The in-game browser dials port 80, so the PES6 entry moves it to the
    /// web panel's port; a key-value title's entry does not.
    #[test]
    fn a_rewrite_suffix_is_emitted_and_replaces_tls_stripping() {
        let mut config = config("[[titles]]\ntitle = \"pes2013\"\n");
        let plain = combined_dnshook_toml(&config, None, &[]);
        assert!(!plain.contains("rewrite_suffix") && plain.contains("tls = \"strip\""));
        config.web.rewrite_suffix = "Revo.Example.com".into();
        let text = combined_dnshook_toml(&config, None, &[]);
        assert!(text.contains("rewrite_suffix = \"revo.example.com\""));
        assert!(!text.contains("tls = \"strip\""));
        // The generated file must load, which also proves strip and rewrite
        // are never written together.
        pes_dnshook::config::Policy::parse(&text).expect("generated config parses");
        let aliases = rewrite_aliases(&config);
        assert_eq!(
            aliases
                .get("pes13-pc-gate-winning-eleven-net.revo.example.com")
                .map(String::as_str),
            Some("pes13-pc-gate.winning-eleven.net")
        );
        assert!(rewrite_aliases(&self::config("")).is_empty());
    }

    #[test]
    fn a_fixed_binary_entry_moves_port_80_to_the_web_panel() {
        let c = config("advertise_ip = \"192.0.2.7\"\n[web]\nport = 8080\n[[titles]]\ntitle = \"pes6\"\n[[titles]]\ntitle = \"pes2013\"\n");
        let toml = combined_dnshook_toml(&c, None, &[]);
        let block = |exe: &str| {
            let at = toml.find(exe).expect("an entry");
            toml[..at].rsplit("[[server]]").next().unwrap().to_string()
        };
        assert!(block("\"PES6.exe\"").contains("80 = 8080"), "{toml}");
        assert!(!block("\"pes2013.exe\"").contains("80 = 8080"), "{toml}");
    }

    /// The shared-host deployment leaves 80 and 443 to the host's Caddy, which
    /// forwards port 80 by Host header, so nothing may bind them and the
    /// downloaded toml moves no port 80; only PES 2009's plain 443 is moved.
    #[test]
    fn the_shared_host_config_binds_neither_80_nor_443_and_moves_only_the_browsers_80() {
        let text = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../deploy/revoserver.shared-host.toml"
        ))
        .expect("shared-host config");
        let c = config(&text);
        assert!(c.turn.enabled && c.game_relay.enabled);
        assert_eq!(c.web.bind, "127.0.0.1");
        assert_eq!(c.web.port, 18081);
        assert!(c.web.secure_cookie);
        assert_eq!(c.web.public_url, "https://revo.example.com");
        assert_eq!(c.web.trusted_proxies, vec!["127.0.0.1".to_string()]);
        assert_eq!(c.advertise_ip, "203.0.113.7");
        assert_eq!(c.web.browser_port, 8081);

        let listeners = c.listeners().expect("listeners");
        let taken = |p: u16| p == 80 || p == 443;
        assert!(!listeners.iter().any(|l| taken(l.port)), "{listeners:?}");
        assert!(!c.own_http_ports().iter().any(|h| taken(h.port)));
        let http = c.http_port(&listeners).expect("http port");
        // Advertised on 80, bound on loopback 18080 behind the host's Caddy.
        assert_eq!(http, Some(80));
        assert_eq!(c.asset_port, 80);
        assert_eq!(
            c.http_bind_addr().unwrap(),
            Some("127.0.0.1:18080".parse().unwrap())
        );
        for p in [
            c.stun_port,
            c.stun_port + 1,
            c.turn.port,
            c.web.port,
            c.web.browser_port,
            c.observability.port,
            c.pes4.port,
        ] {
            assert!(!taken(p), "port {p}");
        }
        // The relay ranges are inclusive; none may reach 80 or 443.
        for (first, last) in [
            (c.turn.relay_port_first, c.turn.relay_port_last),
            (c.game_relay.port_first, c.game_relay.port_last),
            (c.pes4.relay_port_first, c.pes4.relay_port_last),
        ] {
            assert!(!(first..=last).any(taken), "{first}-{last}");
        }

        let toml = combined_dnshook_toml(&c, None, &[]);
        let block = |exe: &str| {
            let at = toml.find(&format!("\"{exe}\"")).expect("an entry");
            let start = toml[..at].rfind("[[server]]").expect("a block start");
            let end = toml[at..].find("\n[[").map_or(toml.len(), |n| at + n);
            toml[start..end].to_string()
        };
        let mut checked = 0;
        for entry in &c.titles {
            let title = Title::from_str(&entry.title).expect("a title");
            let Some(exe) = exe_names(title).first() else {
                continue;
            };
            // Key-value titles' port 80 goes through Caddy by Host. Only PES
            // 2009's plain-on-443 web port and the fixed-binary browser's
            // port 80 are moved.
            let want = match title {
                Title::Pes2009 => Some("443 = 20443"),
                Title::Pes6
                | Title::We2007
                | Title::Pes2008
                | Title::Pes5
                | Title::We9
                | Title::We9Le => Some("80 = 8081"),
                _ => None,
            };
            let b = block(exe);
            match want {
                Some(w) => assert!(b.contains(w), "{title:?}: {b}"),
                None => assert!(
                    !b.contains("{ 80 = ") && !b.contains(", 80 = ") && !b.contains("443 = "),
                    "{title:?}: {b}"
                ),
            }
            checked += 1;
        }
        assert_eq!(checked, 19, "{checked} titles with a hook entry");
    }

    /// The snippet forwards unmatched plain port-80 requests, which is every
    /// game host name, to the HTTP listener, and the panel to the panel.
    #[test]
    fn the_caddy_snippet_forwards_game_http_to_the_http_listener() {
        let snippet = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../deploy/Caddyfile.site-snippet"
        ))
        .expect("snippet");
        assert!(snippet.contains("\nhttp:// {\n\treverse_proxy 127.0.0.1:18080"));
        assert!(snippet.contains("reverse_proxy 127.0.0.1:18081"));
        assert!(snippet.contains("http://:8081"));
    }

    /// The shared-host deployment publishes the panel on loopback behind TLS, so the
    /// client's port 80 goes to the browser listener, not to 8080.
    #[test]
    fn the_shared_host_config_moves_the_in_game_browser_to_its_own_listener() {
        let text = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../deploy/revoserver.full.toml"
        ))
        .expect("deployment config");
        let c = config(&text);
        assert_eq!(c.web.browser_port, 8081);
        let toml = combined_dnshook_toml(&c, None, &[]);
        for exe in ["\"PES6.exe\"", "\"WE2007.exe\""] {
            let at = toml.find(exe).expect("an entry");
            let block = toml[..at].rsplit("[[server]]").next().unwrap();
            assert!(block.contains("80 = 8081"), "{exe}: {toml}");
            assert!(!block.contains("80 = 8080"), "{exe}: {toml}");
        }
        assert_eq!(c.web_browser_base(), "http://pes.example.com");
    }

    /// Every title is on the gate port its client dials, so the downloaded
    /// file moves none of them: PES 2015 to PES 2021 need no port line.
    #[test]
    fn the_shared_host_config_moves_no_gate_of_pes2015_to_pes2021() {
        let text = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../deploy/revoserver.full.toml"
        ))
        .expect("deployment config");
        let c = config(&text);
        let toml = combined_dnshook_toml(&c, None, &[]);
        for exe in [
            "PES2015.exe",
            "PES2016.exe",
            "PES2017.exe",
            "PES2018.exe",
            "PES2019.exe",
            "PES2020.exe",
            "PES2021.exe",
        ] {
            let at = toml.find(&format!("\"{exe}\"")).expect("an entry");
            let block = toml[..at].rsplit("[[server]]").next().unwrap();
            assert!(!block.contains("ports ="), "{exe}: {block}");
        }
    }

    #[test]
    fn an_unconfigured_title_is_written_commented_out() {
        let config = config("advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes2013\"\n");
        let text = combined_dnshook_toml(&config, None, &[]);
        assert!(
            text.contains("PES 2021: not served by this server"),
            "{text}"
        );
        assert!(
            text.contains("# exe = [\"PES2021.exe\", \"FL_2027.exe\"]"),
            "{text}"
        );
        let policy =
            pes_dnshook::config::Policy::parse_for_exe(&text, Some("PES2021.exe")).expect("valid");
        assert!(policy.servers.is_empty(), "{text}");
        let policy =
            pes_dnshook::config::Policy::parse_for_exe(&text, Some("pes2013.exe")).expect("valid");
        assert_eq!(policy.servers.len(), 1, "{text}");
    }

    #[test]
    fn pes2010_to_pes2012_each_get_a_gate_entry_scoped_to_their_executable() {
        let config = config(
            "advertise_ip = \"203.0.113.7\"\nstun_port = 3478\n[[titles]]\ntitle = \"pes2010\"\n[[titles]]\ntitle = \"pes2011\"\n[[titles]]\ntitle = \"pes2012\"\n",
        );
        let text = combined_dnshook_toml(&config, None, &[]);
        for (exe, gate) in [
            ("pes2010.exe", "pes10pcgate-e.winning-eleven.net"),
            ("pes2011.exe", "pes11pcgate-e.winning-eleven.net"),
            ("pes2012.exe", "pes12pcgate-e.winning-eleven.net"),
        ] {
            let policy =
                pes_dnshook::config::Policy::parse_for_exe(&text, Some(exe)).expect("valid");
            assert_eq!(policy.servers.len(), 1, "{exe}: {text}");
            assert!(policy.server_for(gate).is_some(), "{exe}: {text}");
            assert!(
                policy.server_for("pes7stun-e.winning-eleven.net").is_some(),
                "{exe}: {text}"
            );
        }
        // PES 2011's entry does not answer PES 2012's gate.
        let p =
            pes_dnshook::config::Policy::parse_for_exe(&text, Some("pes2011.exe")).expect("valid");
        assert!(p.server_for("pes12pcgate-e.winning-eleven.net").is_none());
    }

    #[test]
    fn pes2008_gets_its_gate_and_its_import_table_and_patches() {
        let config = config("advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes2008\"\n");
        let text = combined_dnshook_toml(&config, None, &[]);
        let policy =
            pes_dnshook::config::Policy::parse_for_exe(&text, Some("PES2008.exe")).expect("valid");
        assert_eq!(
            policy.server_for("pes7pcgate-e.winning-eleven.net"),
            Some(0),
            "{text}"
        );
        assert_eq!(policy.import_tables, vec![(0xcda000, 0xcda800)], "{text}");
        assert_eq!(policy.patches.len(), 1, "{text}");
        assert!(
            !policy.patches.iter().any(|p| p.address == 0xc9d940),
            "the registration code check is the game's own: {text}"
        );
        // Another game reading the same file gets neither.
        let other =
            pes_dnshook::config::Policy::parse_for_exe(&text, Some("pes2009.exe")).expect("valid");
        assert!(
            other.import_tables.is_empty() && other.patches.is_empty(),
            "{text}"
        );
    }

    #[test]
    fn pes2014_gets_the_menu_flag_write_scoped_to_its_executable() {
        let config = config("advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes2014\"\n");
        let text = combined_dnshook_toml(&config, None, &[]);
        let policy =
            pes_dnshook::config::Policy::parse_for_exe(&text, Some("pes2014.exe")).expect("valid");
        assert_eq!(policy.memory_writes.len(), 1, "{text}");
        assert_eq!(policy.memory_writes[0].bytes, vec![1; 5], "{text}");
        let other =
            pes_dnshook::config::Policy::parse_for_exe(&text, Some("pes2013.exe")).expect("valid");
        assert!(other.memory_writes.is_empty(), "{text}");
    }

    #[test]
    fn a_direct_ip_title_still_gets_a_server_entry_for_its_connection_test() {
        let config = config(
            "advertise_ip = \"203.0.113.7\"\nstun_port = 3478\n[[titles]]\ntitle = \"pes5\"\n",
        );
        let text = combined_dnshook_toml(&config, None, &[]);
        assert!(text.contains("we9stun.winning-eleven.net"), "{text}");
    }

    #[test]
    fn own_ports_are_written_as_a_move_from_the_default() {
        let config = config(
            "advertise_ip = \"203.0.113.7\"\n\
             [[titles]]\ntitle = \"pes2013\"\nports = { gate = 15010 }\n\
             own_ports = { gate = 25010, http = 25080, asset = 25001 }\n",
        );
        let text = combined_dnshook_toml(&config, None, &[]);
        assert!(text.contains("15010 = 25010"), "{text}");
        assert!(text.contains("80 = 25080"), "{text}");
        assert!(text.contains("5000 = 25001"), "{text}");
    }

    #[test]
    fn pes2009_redirects_its_gate_and_web_hosts_with_tls_stripped() {
        let config = config(
            "advertise_ip = \"203.0.113.7\"\nstun_port = 3478\n\
             [[titles]]\ntitle = \"pes2009\"\nown_ports = { http = 20080, https = 20443 }\n",
        );
        let text = combined_dnshook_toml(&config, None, &[]);
        pes_dnshook::config::Policy::parse(&text).expect("valid dnshook config");
        assert!(text.contains("pes09pcgate-e.winning-eleven.net"), "{text}");
        assert!(text.contains("pes2009web.winning-eleven.net"), "{text}");
        assert!(text.contains("pes7stun-e.winning-eleven.net"), "{text}");
        assert!(text.contains("tls = \"strip\""), "{text}");
        assert!(
            text.contains("80 = 20080") && text.contains("443 = 20443"),
            "{text}"
        );
        // The panel's port does not take 80 from the title's own web service.
        let with_panel = Config::from_toml(
            "advertise_ip = \"203.0.113.7\"\n[web]\nport = 8080\n\
             [[titles]]\ntitle = \"pes2009\"\nown_ports = { http = 20080, https = 20443 }\n",
        )
        .expect("valid config");
        let text2 = combined_dnshook_toml(&with_panel, None, &[]);
        let block = text2
            .split("# PES 2009\n")
            .nth(1)
            .and_then(|b| b.split("\n\n").next())
            .unwrap_or_default();
        assert!(
            block.contains("80 = 20080") && !block.contains("80 = 8080"),
            "{text2}"
        );
        let policy =
            pes_dnshook::config::Policy::parse_for_exe(&text, Some("PES2009.EXE")).unwrap();
        assert_eq!(policy.servers.len(), 1, "{text}");
    }

    #[test]
    fn stun_is_included_only_when_this_deployment_runs_it() {
        let off = config(
            "advertise_ip = \"203.0.113.7\"\nstun_port = 0\n[[titles]]\ntitle = \"pes2013\"\n",
        );
        assert!(!combined_dnshook_toml(&off, None, &[]).contains("stun"));

        let on = config(
            "advertise_ip = \"203.0.113.7\"\nstun_port = 3478\n[[titles]]\ntitle = \"pes2013\"\n",
        );
        assert!(combined_dnshook_toml(&on, None, &[]).contains("pes13pcstun-e.winning-eleven.net"));
    }

    #[test]
    fn the_combined_file_has_one_scoped_entry_per_configured_title() {
        let config = config(
            "advertise_ip = \"203.0.113.7\"\n\
             [[titles]]\ntitle = \"pes2013\"\n\
             [[titles]]\ntitle = \"pes2017\"\n\
             [[titles]]\ntitle = \"pes2021\"\n",
        );
        let text = combined_dnshook_toml(&config, None, &[]);
        // Plain `parse` (no running process to check against) drops every
        // exe-scoped entry, which is every entry this generator writes; the
        // file is still syntactically valid, and each title's own entry is
        // reachable when parsed for that title's own executable.
        pes_dnshook::config::Policy::parse(&text).expect("valid dnshook config");
        assert!(text.contains("exe = [\"pes2013.exe\"]"), "{text}");
        assert!(text.contains("exe = [\"PES2017.exe\"]"), "{text}");
        assert!(
            text.contains("exe = [\"PES2021.exe\", \"FL_2027.exe\"]"),
            "{text}"
        );
        assert_eq!(
            pes_dnshook::config::Policy::parse_for_exe(&text, Some("pes2013.exe"))
                .unwrap()
                .servers
                .len(),
            1
        );
        assert_eq!(
            pes_dnshook::config::Policy::parse_for_exe(&text, Some("PES2017.exe"))
                .unwrap()
                .servers
                .len(),
            1
        );
        assert_eq!(
            pes_dnshook::config::Policy::parse_for_exe(&text, Some("PES2021.exe"))
                .unwrap()
                .servers
                .len(),
            2
        );
        // FL27 is a PES 2021 build and gets PES 2021's entries; Konami's NTL
        // hosts are blocked there.
        let fl27 = pes_dnshook::config::Policy::parse_for_exe(&text, Some("FL_2027.exe")).unwrap();
        assert_eq!(fl27.servers.len(), 2);
        assert_eq!(
            fl27.resolve("ntlus.service.konami.net"),
            &pes_dnshook::config::Action::Block
        );
    }

    #[test]
    fn pes6_and_we2007_share_a_host_with_disjoint_exe_filters() {
        let config = config(
            "advertise_ip = \"203.0.113.7\"\n\
             [[titles]]\ntitle = \"pes6\"\n\
             [[titles]]\ntitle = \"we2007\"\nports = { gate = 0 }\nown_ports = { gate = 20881 }\n",
        );
        let text = combined_dnshook_toml(&config, None, &[]);
        // Both entries name the same host; only `exe` tells them apart, and
        // the hook's own parser must accept that without complaint.
        pes_dnshook::config::Policy::parse(&text).expect("valid dnshook config");

        let pes6 = pes_dnshook::config::Policy::parse_for_exe(&text, Some("PES6.exe")).unwrap();
        assert_eq!(pes6.servers.len(), 1, "{text}");
        assert!(!pes6.moves_ports(), "PES6 keeps the default port");

        let we2007 = pes_dnshook::config::Policy::parse_for_exe(&text, Some("WE2007.exe")).unwrap();
        assert_eq!(we2007.servers.len(), 1, "{text}");
        assert!(
            we2007.moves_ports(),
            "WE2007 is moved off the default PES6 owns"
        );
    }

    #[test]
    fn a_steam_id_precedes_every_server_entry_and_is_absent_when_unlinked() {
        let config = config("advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes2021\"\n");

        let with_steam = combined_dnshook_toml(&config, Some(76561198000000001), &[]);
        let steam_line = with_steam
            .find("steam_id = \"76561198000000001\"")
            .expect("steam_id present");
        let server_line = with_steam.find("[[server]]").expect("a server entry");
        assert!(steam_line < server_line, "{with_steam}");
        let policy = pes_dnshook::config::Policy::parse(&with_steam).expect("valid dnshook config");
        assert_eq!(policy.steam_id, Some(76561198000000001));

        let without_steam = combined_dnshook_toml(&config, None, &[]);
        assert!(!without_steam.contains("steam_id"), "{without_steam}");
    }

    #[test]
    fn a_linked_pes6_cd_key_becomes_a_registry_block_the_hook_parses() {
        let config = config("advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes6\"\n");
        let text = combined_dnshook_toml(
            &config,
            None,
            &[("pes6".to_string(), "ABCDE12345ABCDE12345".to_string())],
        );
        assert!(
            text.contains(r"key = 'HKEY_LOCAL_MACHINE\SOFTWARE\KONAMIPES6\PES6'"),
            "{text}"
        );
        assert!(text.contains("code = \"ABCDE12345ABCDE12345\""), "{text}");

        let policy = pes_dnshook::config::Policy::parse(&text).expect("valid dnshook config");
        let key =
            pes_dnshook::registry::normalize_key(r"HKEY_LOCAL_MACHINE\SOFTWARE\KONAMIPES6\PES6")
                .unwrap();
        assert_eq!(
            policy.registry.value(&key, "code"),
            Some(&pes_dnshook::registry::RegValue::Sz(
                "ABCDE12345ABCDE12345".into()
            ))
        );
        // The Wow6432Node spelling answers the same key.
        let wow_key = pes_dnshook::registry::normalize_key(
            r"HKEY_LOCAL_MACHINE\SOFTWARE\Wow6432Node\KONAMIPES6\PES6",
        )
        .unwrap();
        assert_eq!(key, wow_key);
        assert_eq!(
            policy.registry.value(&wow_key, "code"),
            Some(&pes_dnshook::registry::RegValue::Sz(
                "ABCDE12345ABCDE12345".into()
            ))
        );
    }

    #[test]
    fn the_2005_titles_redirect_their_connection_test_and_web_hosts() {
        let config = config(
            "advertise_ip = \"203.0.113.7\"\nstun_port = 3478\n[web]\nport = 8080\nbrowser_port = 8081\n\
             [[titles]]\ntitle = \"pes5\"\nports = { account = 20202, menu = 20201, lobby = 20200 }\n\
             [[titles]]\ntitle = \"we9\"\nports = { account = 20202, menu = 20201, lobby = 20200 }\n\
             [[titles]]\ntitle = \"we9le\"\nports = { account = 20202, menu = 20201, lobby = 20200 }\n",
        );
        let text = combined_dnshook_toml(&config, None, &[]);
        let policy = pes_dnshook::config::Policy::parse(&text).expect("valid dnshook config");
        for (exe, title) in [
            ("PES5.exe", "pes5"),
            ("WE9.exe", "we9"),
            ("WE9LE.exe", "we9le"),
        ] {
            let block = text
                .split("[[server]]")
                .find(|b| b.contains(&format!("\"{exe}\"")))
                .unwrap_or_else(|| panic!("no server entry for {title}: {text}"));
            for host in [
                "pes5gate-ec.winning-eleven.net",
                "pes5web.winning-eleven.net",
                "we9stun.winning-eleven.net",
            ] {
                assert!(block.contains(host), "{title} lacks {host}: {block}");
            }
            assert!(block.contains("to = \"203.0.113.7\""), "{block}");
            assert!(block.contains("80 = 8081"), "{block}");
        }
        let _ = policy;
    }

    #[test]
    fn a_linked_pes5_cd_key_becomes_its_own_registry_block() {
        let config = config("advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes5\"\n");
        let text = combined_dnshook_toml(
            &config,
            None,
            &[("pes5".to_string(), "ZZZZZ99999ZZZZZ99999".into())],
        );
        assert!(
            text.contains(r"key = 'HKEY_LOCAL_MACHINE\SOFTWARE\KONAMIPES5\PES5'"),
            "{text}"
        );
        let policy = pes_dnshook::config::Policy::parse(&text).expect("valid dnshook config");
        for path in [
            r"HKEY_LOCAL_MACHINE\SOFTWARE\KONAMIPES5\PES5",
            r"HKEY_LOCAL_MACHINE\SOFTWARE\Wow6432Node\KONAMIPES5\PES5",
        ] {
            let key = pes_dnshook::registry::normalize_key(path).unwrap();
            assert_eq!(
                policy.registry.value(&key, "code"),
                Some(&pes_dnshook::registry::RegValue::Sz(
                    "ZZZZZ99999ZZZZZ99999".into()
                )),
                "{path}"
            );
        }
    }

    #[test]
    fn a_registry_block_carries_the_install_folder_the_hook_fills_in() {
        let config = config("advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes6\"\n");
        let text = combined_dnshook_toml(
            &config,
            None,
            &[("pes6".to_string(), "ABCDE12345ABCDE12345".to_string())],
        );
        let mut policy = pes_dnshook::config::Policy::parse(&text).expect("valid dnshook config");
        policy.registry.expand_placeholders(r"D:\Games\PES6");
        let key =
            pes_dnshook::registry::normalize_key(r"HKEY_LOCAL_MACHINE\SOFTWARE\KONAMIPES6\PES6")
                .unwrap();
        // A portable copy: no key of its own on the machine.
        policy.registry.import(&key, None);
        let sz = |s: &str| Some(pes_dnshook::registry::RegValue::Sz(s.into()));
        assert_eq!(
            policy.registry.value(&key, "installdir").cloned(),
            sz(r"D:\Games\PES6\")
        );
        assert_eq!(
            policy.registry.value(&key, "installfrom").cloned(),
            sz("D:")
        );
        assert_eq!(
            policy.registry.value(&key, "lang_e"),
            Some(&pes_dnshook::registry::RegValue::Dword(1))
        );
    }

    #[test]
    fn a_pes_2013_key_answers_code_and_installdir_and_falls_back_to_a_version() {
        let config = config("advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes2013\"\n");
        let text = combined_dnshook_toml(
            &config,
            None,
            &[("pes2013".to_string(), "ABCDE12345FGHIJ67890".into())],
        );
        let mut policy = pes_dnshook::config::Policy::parse(&text).expect("valid dnshook config");
        policy.registry.expand_placeholders(r"C:\Games\PES2013");
        let key = pes_dnshook::registry::normalize_key(
            r"HKEY_LOCAL_MACHINE\SOFTWARE\Wow6432Node\KONAMI\PES2013",
        )
        .unwrap();
        let sz = |s: &str| Some(pes_dnshook::registry::RegValue::Sz(s.into()));
        // A patched install's own version shows through the fallback.
        policy.registry.import(
            &key,
            Some(vec![(
                "version".into(),
                pes_dnshook::registry::RegValue::Sz("1.04.0000".into()),
            )]),
        );
        assert_eq!(
            policy.registry.value(&key, "code").cloned(),
            sz("ABCDE12345FGHIJ67890")
        );
        assert_eq!(
            policy.registry.value(&key, "installdir").cloned(),
            sz(r"C:\Games\PES2013\")
        );
        assert_eq!(
            policy.registry.value(&key, "version").cloned(),
            sz("1.04.0000"),
            "{text}"
        );
    }

    #[test]
    fn an_unlinked_cd_key_is_written_commented_out_with_its_placeholder() {
        let config = config("advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes6\"\n");
        let text = combined_dnshook_toml(&config, None, &[]);
        assert!(!text.lines().any(|l| l == "[[registry]]"), "{text}");
        assert!(
            text.contains("# PES6 CD key: no CD key linked on the account page"),
            "{text}"
        );
        assert!(text.contains("# code = \"%CD_KEY%\""), "{text}");
        assert!(pes_dnshook::config::Policy::parse(&text)
            .expect("valid dnshook config")
            .registry
            .is_empty());
    }

    #[test]
    fn a_linked_key_for_a_game_not_served_stays_commented_out() {
        let config = config("advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes2013\"\n");
        let text = combined_dnshook_toml(
            &config,
            None,
            &[("pes6".to_string(), "ABCDE12345ABCDE12345".to_string())],
        );
        assert!(
            text.contains("# PES6 CD key: not served by this server"),
            "{text}"
        );
        assert!(text.contains("# code = \"ABCDE12345ABCDE12345\""), "{text}");
        assert!(pes_dnshook::config::Policy::parse(&text)
            .expect("valid dnshook config")
            .registry
            .is_empty());
    }

    #[test]
    fn we2007_and_we9le_keys_go_under_their_own_registry_paths() {
        let config = config(
            "advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"we2007\"\n[[titles]]\ntitle = \"we9le\"\n",
        );
        let keys = [
            ("we2007".to_string(), "WWWWW22222WWWWW22222".to_string()),
            ("we9le".to_string(), "LLLLL33333LLLLL33333".to_string()),
        ];
        let text = combined_dnshook_toml(&config, None, &keys);
        let policy = pes_dnshook::config::Policy::parse(&text).expect("valid dnshook config");
        for (path, value) in [
            (
                r"HKEY_LOCAL_MACHINE\SOFTWARE\Wow6432Node\KONAMIWEXU\WEXU",
                "WWWWW22222WWWWW22222",
            ),
            (
                r"HKEY_LOCAL_MACHINE\SOFTWARE\KONAMI\WE9LEK",
                "LLLLL33333LLLLL33333",
            ),
        ] {
            let key = pes_dnshook::registry::normalize_key(path).unwrap();
            assert_eq!(
                policy.registry.value(&key, "code"),
                Some(&pes_dnshook::registry::RegValue::Sz(value.into())),
                "{text}"
            );
        }
    }

    #[test]
    fn hook_target_is_the_public_url_name_when_there_is_one() {
        let c = config(
            "advertise_ip = \"203.0.113.7\"\n[web]\npublic_url = \"https://revo.example.org/\"\n[[titles]]\ntitle = \"pes6\"\n",
        );
        let text = combined_dnshook_toml(&c, None, &[]);
        let block = text
            .split("[[server]]")
            .find(|b| b.contains("pes6gate-ec.winning-eleven.net"))
            .unwrap();
        assert!(block.contains("to = \"revo.example.org\""), "{block}");
    }

    #[test]
    fn explicit_advertise_host_wins_over_the_public_url() {
        let c = config(
            "advertise_ip = \"203.0.113.7\"\nadvertise_host = \"Play.Example.NET\"\n[web]\npublic_url = \"https://revo.example.org\"\n[[titles]]\ntitle = \"pes6\"\n",
        );
        let text = combined_dnshook_toml(&c, None, &[]);
        assert!(text.contains("to = \"play.example.net\""), "{text}");
    }

    #[test]
    fn an_address_or_localhost_public_url_falls_back_to_the_ip() {
        for url in [
            "http://198.51.100.9:8080",
            "http://[2001:db8::1]",
            "http://localhost:8080",
            "http://10.0.0.5",
        ] {
            let c = config(&format!(
                "advertise_ip = \"203.0.113.7\"\n[web]\npublic_url = \"{url}\"\n[[titles]]\ntitle = \"pes6\"\n"
            ));
            assert_eq!(c.advertise_host(), "203.0.113.7", "{url}");
            let text = combined_dnshook_toml(&c, None, &[]);
            assert!(text.contains("to = \"203.0.113.7\""), "{url}: {text}");
        }
    }

    #[test]
    fn a_tls_stripping_entry_without_port_moves_keeps_the_address() {
        let c = config(
            "advertise_ip = \"203.0.113.7\"\n[web]\npublic_url = \"https://revo.example.org\"\n[[titles]]\ntitle = \"pes2013\"\n",
        );
        let plan = hook_plan(&c, Title::Pes2013).unwrap();
        let target = hook_target(&c, Title::Pes2013, &BTreeMap::new());
        assert_eq!(target, "203.0.113.7");
        let _ = plan;
    }

    #[test]
    fn the_direct_ip_text_keeps_the_address() {
        let c = config(
            "advertise_ip = \"203.0.113.7\"\nadvertise_host = \"revo.example.org\"\n[web]\npublic_url = \"https://revo.example.org\"\n[[titles]]\ntitle = \"pes5\"\n",
        );
        let readme = crate::game_files::game_readme_for_test(&c, Title::Pes5);
        assert!(readme.contains("address: 203.0.113.7"), "{readme}");
        assert!(!readme.contains("revo.example.org"), "{readme}");
    }
}
