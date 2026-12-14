//! Start the actual binary and see what it binds.
//!
//! Every other test in this workspace exercises a library. Three bugs got past
//! all of them because they only appear when the process runs: a key-value
//! deployment binding the other era's ports, the default configuration asking
//! for one port twice and dying with an error that named neither the port nor
//! the service, and listeners served by the wrong dialect's profile. Each was
//! found by running the server and reading the log, which is not a method that
//! survives being forgotten.
//!
//! So this starts `pes-server` as a child process, waits for it to say it is up,
//! and checks what is actually listening. A port that should be open is
//! connected to; a port that should not be is checked by binding it, which
//! succeeds only if nothing holds it.
//!
//! # Why these tests hold a lock
//!
//! Ports are global to the machine. Several of these configurations name the
//! real ports a game binary dials, which cannot be remapped, so two of these
//! tests running at once would fight over them. They share one mutex, which
//! serialises them within this test binary. Nothing stops another process on the
//! machine from holding one, so each test checks its ports are free first and
//! says so plainly rather than reporting a bug that is not there.

use std::io::{BufRead, BufReader};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How long to wait for the server to report itself up.
const READY_TIMEOUT: Duration = Duration::from_secs(20);

/// The line the server prints when every listener is bound.
const READY_LINE: &str = "all services up";

fn port_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// A child server, killed when it goes out of scope.
///
/// The drop matters more than it looks: a test that fails an assertion would
/// otherwise leave a process holding the ports the next test needs, and the
/// failure after it would be about ports rather than about the bug.
struct Server {
    child: Child,
    /// Everything it printed up to and including the ready line.
    log: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    /// Start the binary with `config` written to a temporary file.
    ///
    /// An empty string means no file at all, which is how a deployment with no
    /// configuration is tested: the loader treats a missing file as the default
    /// configuration, and that path is the one that had the duplicate bind.
    ///
    /// The server runs in that temporary directory, because the files it keeps -
    /// the database, its event log and the account store -- are relative to
    /// its working directory, and a test must not write them into the checkout.
    fn start(name: &str, config: &str) -> Result<Self, String> {
        let dir = std::env::temp_dir().join(format!("pes-startup-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join("config.toml");
        if config.is_empty() {
            let _ = std::fs::remove_file(&path);
        } else {
            std::fs::write(&path, config).map_err(|e| e.to_string())?;
        }

        let mut child = Command::new(env!("CARGO_BIN_EXE_revoserver"))
            .current_dir(&dir)
            .env("PES_CONFIG", &path)
            .env("RUST_LOG", "info")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("spawning the server: {e}"))?;

        // Both streams, on threads, so a server that never becomes ready cannot
        // block this test forever. Both, because the log subscriber writes to
        // stdout and a start-up error goes to stderr, and a test that watched
        // only one of them would see an empty log and report the wrong thing.
        let (tx, rx) = mpsc::channel();
        for stream in [
            Box::new(child.stdout.take().expect("piped")) as Box<dyn std::io::Read + Send>,
            Box::new(child.stderr.take().expect("piped")),
        ] {
            let tx = tx.clone();
            std::thread::spawn(move || {
                // Read to the end even once nobody is listening: closing the
                // pipe would make the server's next log write fail, and a
                // test of something that logs after start-up would be
                // testing that failure instead.
                let mut listening = true;
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    if listening && tx.send(line).is_err() {
                        listening = false;
                    }
                }
            });
        }
        // The loop below ends when every sender is gone, so this one must not
        // outlive the spawn.
        drop(tx);

        let mut log = String::new();
        let deadline = Instant::now() + READY_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                let _ = child.kill();
                return Err(format!(
                    "never reported \"{READY_LINE}\". It printed:\n{log}"
                ));
            }
            match rx.recv_timeout(left) {
                Ok(line) => {
                    let line = strip_ansi(&line);
                    let ready = line.contains(READY_LINE);
                    log.push_str(&line);
                    log.push('\n');
                    if ready {
                        return Ok(Server { child, log });
                    }
                }
                Err(_) => {
                    let _ = child.kill();
                    return Err(format!("exited before reporting ready. It printed:\n{log}"));
                }
            }
        }
    }

    /// Whether the process is still running.
    ///
    /// Checked after the ready line, because a server that binds everything and
    /// then falls over is still a broken server.
    fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

/// Drop the colour escapes the log subscriber writes when it thinks it has a
/// terminal.
///
/// Stripped rather than turned off through the environment, because whether a
/// subscriber honours `NO_COLOR` is its business and this test should not depend
/// on it. Without this, a line reads `titles<esc>[0m=pes6` and a search for
/// `titles=pes6` finds nothing.
fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        // A control sequence runs to its first alphabetic byte.
        for c in chars.by_ref() {
            if c.is_ascii_alphabetic() {
                break;
            }
        }
    }
    out
}

/// Whether something accepts a connection here.
fn is_listening(port: u16) -> bool {
    TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        Duration::from_millis(500),
    )
    .is_ok()
}

/// Whether this port can be bound, which is how a port is checked to be unused.
fn is_free(port: u16) -> bool {
    TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).is_ok()
}

/// Fail with an environment message rather than a bug report when a port this
/// test needs is already taken by something else.
///
/// The ports these tests pick are all below 32768, which is where this
/// platform's ephemeral range starts. They used to sit inside it, and an
/// unrelated outbound connection on the same machine would take one for a
/// moment and fail a test that had found a real bug four times.
fn require_free(ports: &[u16]) {
    for port in ports {
        assert!(
            is_free(*port),
            "port {port} is already in use on this host, so this test cannot tell \
             whether the server would have bound it. Stop whatever holds it and re-run.",
        );
    }
}

/// A deployment with no configuration file serves PES6 on its documented ports.
///
/// This is the path that asked for 10881 twice, once as PES6's gate (which for
/// that era is the news service) and once as an ordinary lobby listener, and
/// died at start-up. Every library test passed.
#[test]
fn the_default_configuration_comes_up() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    let wanted = [10881u16, 20200, 20201, 20202, 20203];
    require_free(&wanted);

    let mut server = Server::start("default", "").expect("the default configuration starts");
    for port in wanted {
        assert!(
            is_listening(port),
            "nothing on {port}. Log:\n{}",
            server.log
        );
    }
    assert!(server.is_running(), "it bound everything and then exited");
    assert!(server.log.contains("titles=pes6"), "Log:\n{}", server.log);
}

/// A key-value deployment binds its own ports and none from the other era.
///
/// A PES 2021 configuration used to bind PES6's four as well as its own, and
/// report itself as serving PES6, because the fallback meant for an empty
/// configuration triggered on "no fixed-binary titles" instead.
#[test]
fn a_key_value_deployment_binds_nothing_from_the_other_era() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mine = [19010u16, 19012, 19013, 19014];
    let theirs = [10881u16, 20200, 20201, 20202, 20203];
    require_free(&mine);
    require_free(&theirs);

    let config = "\
advertise_ip = \"127.0.0.1\"
http_port = 19080

[[titles]]
title = \"pes2021\"
ports = { gate = 19010, lobby = 19012, menu = 19013, account = 19014 }
";
    let mut server = Server::start("keyvalue", config).expect("a PES 2021 deployment starts");
    for port in mine {
        assert!(
            is_listening(port),
            "nothing on {port}. Log:\n{}",
            server.log
        );
    }
    for port in theirs {
        assert!(
            is_free(port),
            "bound {port}, which belongs to the fixed-binary era. Log:\n{}",
            server.log,
        );
    }
    assert!(server.is_running());
    assert!(
        server.log.contains("titles=pes2021"),
        "Log:\n{}",
        server.log
    );
}

/// A title that cannot answer says so to whoever runs the server, not only to
/// whoever reads the source.
///
/// WE9 has never been run on a client (FramingOnly), and the caveat says so. An operator who is not told that sees a listening
/// port and assumes a title tested end to end.
#[test]
fn an_unconfirmed_title_says_so_at_start_up() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    require_free(&[19110, 19180]);

    let config = "\
advertise_ip = \"127.0.0.1\"
http_port = 19180

[[titles]]
title = \"we9\"
ports = { gate = 19110 }
";
    let server = Server::start("caveat", config).expect("starts");
    assert!(
        server.log.contains("support=FramingOnly"),
        "no caveat for a title that does not work end to end. Log:\n{}",
        server.log,
    );
}

/// Caddy's plain listener for the in-game browser (compose publishes it; the
/// server does not bind it). Must equal `[web] browser_port` in the deployment config.
const BROWSER_LISTENER: u16 = 8081;

/// The reference deployment configuration (`deploy/revoserver.full.toml`) comes up for
/// every title in it, and binds the TCP ports `deploy/docker-compose.yml`
/// publishes.
///
/// The config is the shipped file with its container paths made relative, so
/// a title added to one and not the other, or two titles taking one port, fails
/// here and not on the host. Skipped when this host will not let a test bind
/// port 80 (the key-value discovery service).
#[test]
fn the_closed_alpha_configuration_comes_up() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    let published: Vec<u16> = include_str!("../../../deploy/docker-compose.yml")
        .lines()
        .filter_map(|l| l.trim().strip_prefix("- \""))
        .filter_map(|l| l.strip_suffix("/tcp\""))
        .filter_map(|l| l.split(':').next()?.parse().ok())
        .filter(|p| *p != 443 && *p != BROWSER_LISTENER)
        .collect();
    // the reference deployment is 13 gates, 4 shared service ports and 3 own ports of
    // WE2007 and PES 2009, plus port 80 for HTTP. A title added with ports of
    // its own makes this fail, which is the point: every title shares the four
    // service ports (docs/networking.md).
    assert_eq!(
        published.len(),
        21,
        "the deployment publishes 20 game ports and 80; read {published:?}"
    );
    let mut wanted = published.clone();
    wanted.extend([8080, 3478]);
    if !is_free(80) {
        eprintln!("skipped: port 80 cannot be bound here");
        return;
    }
    require_free(&wanted);

    let config = include_str!("../../../deploy/revoserver.full.toml")
        .replace("/data/", "")
        .replace("\"auto\"", "\"127.0.0.1\"");
    let mut server = Server::start("alpha", &config).expect("the deployment configuration starts");
    assert!(
        server.log.contains("registered"),
        "the deployment runs registered mode. Log:\n{}",
        server.log
    );
    assert!(
        include_str!("../../../deploy/revoserver.full.toml")
            .contains(&format!("browser_port = {BROWSER_LISTENER}")),
        "browser_port differs from the Caddy listener"
    );
    for port in &published {
        assert!(
            is_listening(*port),
            "compose publishes {port} and nothing listens. Log:\n{}",
            server.log
        );
    }
    // And the server binds no game port compose does not publish.
    for line in server
        .log
        .lines()
        .filter(|l| l.contains("service=") && l.contains(" listening"))
        .filter(|l| !l.contains("web-panel") && !l.contains("health-metrics"))
    {
        let port: u16 = line
            .split("port=")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|p| p.parse().ok())
            .unwrap_or_else(|| panic!("no port in {line}"));
        assert!(
            published.contains(&port),
            "the deployment binds {port} and compose does not publish it: {line}"
        );
    }
    for title in [
        "pes5", "we9", "we9le", "pes6", "we2007", "pes2008", "pes2009", "pes2010", "pes2011",
        "pes2012", "pes2013", "pes2014", "pes2015", "pes2016", "pes2017", "pes2018", "pes2019",
        "pes2020", "pes2021",
    ] {
        assert!(
            server.log.contains(title),
            "{title} missing. Log:\n{}",
            server.log
        );
    }
    assert!(
        server.log.contains("pes4 pairing service listening"),
        "Log:\n{}",
        server.log
    );
    assert!(!server.log.contains(" ERROR "), "Log:\n{}", server.log);
    assert!(server.is_running());
}

/// The 2005 titles bind their own ports and none of the 2006 ones.
///
/// The two generations share a framing and disagree on seven packet ids, so a
/// client that reached the wrong port would get answers that decode and mean
/// something else. The server could not serve PES5 at all until recently: it
/// registered only the PES6 profiles and looked up ports by role without
/// checking which title owned them.
#[test]
fn a_2005_deployment_binds_its_own_ports() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mine = [20100u16, 20101, 20102];
    let theirs = [20200u16, 20201, 20202, 20203];
    require_free(&mine);
    require_free(&theirs);

    let mut server = Server::start(
        "pes5",
        "advertise_ip = \"127.0.0.1\"\n\n[[titles]]\ntitle = \"pes5\"\n",
    )
    .expect("a PES5 deployment starts");

    for port in mine {
        assert!(
            is_listening(port),
            "nothing on {port}. Log:\n{}",
            server.log
        );
    }
    for port in theirs {
        assert!(
            is_free(port),
            "bound the 2006 port {port}. Log:\n{}",
            server.log
        );
    }
    assert!(server.is_running());
    assert!(server.log.contains("titles=pes5"), "Log:\n{}", server.log);
}

/// PES5, WE9, WE9 LE and PES6 together each get their own gate. WE9 and WE9
/// LE need lobby and menu ports of their own beside PES5, whose defaults they
/// share. The gate used to be bound once, for the first fixed-binary title configured, which left the second
/// one's gate port unbound and its clients with nowhere to connect.
#[test]
fn each_2005_and_2006_title_gets_its_own_gate() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    let gates = [10881u16, 16001, 18001, 19501];
    require_free(&gates);
    require_free(&[
        20100, 20101, 20102, 20103, 20104, 20110, 20111, 20120, 20121, 20200, 20201, 20202, 20203,
    ]);

    let mut server = Server::start(
        "pes5-family-and-pes6",
        "advertise_ip = \"127.0.0.1\"\n\n[[titles]]\ntitle = \"pes6\"\n\n[[titles]]\ntitle = \"pes5\"\n\n\
         [[titles]]\ntitle = \"we9\"\nports = { lobby = 20110, menu = 20111 }\n\n\
         [[titles]]\ntitle = \"we9le\"\nports = { lobby = 20120, menu = 20121 }\n",
    )
    .expect("a PES5, WE9, WE9 LE and PES6 deployment starts");

    for port in gates {
        assert!(
            is_listening(port),
            "nothing on gate {port}. Log:\n{}",
            server.log
        );
    }
    assert!(server.is_running());
}

/// An argument the server does not understand is refused by name.
///
/// It used to parse none at all, so `--config foo.toml` was accepted, ignored,
/// and the server came up on a different configuration without a word. An
/// operator debugging that would be reading the wrong file.
#[test]
fn an_unknown_argument_is_refused_by_name() {
    let out = Command::new(env!("CARGO_BIN_EXE_revoserver"))
        .arg("--nonsense")
        .output()
        .expect("runs");
    assert!(
        !out.status.success(),
        "an unknown argument started a server"
    );
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(
        text.contains("--nonsense"),
        "the message must name it: {text}"
    );
}

/// `--config` selects the file, so an operator who passes it is reading what the
/// server read.
#[test]
fn the_config_flag_is_honoured() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    require_free(&[19210, 19280]);

    let dir = std::env::temp_dir().join(format!("pes-startup-flag-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("named.toml");
    std::fs::write(
        &path,
        "advertise_ip = \"127.0.0.1\"\nhttp_port = 19280\n\n\
         [[titles]]\ntitle = \"pes2021\"\nports = { gate = 19210 }\n",
    )
    .expect("write");

    let mut child = Command::new(env!("CARGO_BIN_EXE_revoserver"))
        .current_dir(&dir)
        .arg("--config")
        .arg(&path)
        .env_remove("PES_CONFIG")
        .env("RUST_LOG", "info")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawns");

    // Long enough to bind, then checked directly rather than by reading the log.
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && !is_listening(19210) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let bound = is_listening(19210);
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        bound,
        "the port named only in the --config file was not bound"
    );
}

/// A configuration naming an unknown title is refused at start-up rather than
/// producing a server that serves nothing and says it is up.
#[test]
fn an_unknown_title_is_refused() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    let started = Server::start(
        "unknown",
        "advertise_ip = \"127.0.0.1\"\n\n[[titles]]\ntitle = \"pes2035\"\n",
    );
    let Err(message) = started else {
        panic!("an unknown title started a server");
    };
    assert!(
        message.contains("exited") || message.contains("unknown title"),
        "expected a refusal, got: {message}",
    );
}

/// A deployment chooses which countries its players are offered.
///
/// The picker is the first screen a 2021 client shows before login, and its
/// contents are a deployment's choice rather than a fact about the game. This
/// checks the configuration is accepted and the server comes up on it; an empty
/// one keeps the built-in list, because a picker with no entries is a screen a
/// player cannot leave.
#[test]
fn a_2021_deployment_can_choose_its_own_nations() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    require_free(&[19210, 19212]);

    let config = "\
advertise_ip = \"127.0.0.1\"
http_port = 0
asset_port = 19212

[[titles]]
title = \"pes2021\"
ports = { gate = 19210 }

[pes2021]
default_nation = \"PL\"
notice_html = \"<p>a deployment's own notice</p>\"
nations = [
    { code = \"PL\", name = \"Poland\" },
    { code = \"CZ\", name = \"Czechia\" },
]
";
    let mut server = Server::start("nations", config).expect("starts");
    assert!(server.is_running(), "Log:\n{}", server.log);
    assert!(
        server.log.contains("titles=pes2021"),
        "Log:\n{}",
        server.log
    );
}

/// A configuration that says nothing about the 2021 settings still runs.
#[test]
fn the_2021_settings_are_optional() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    require_free(&[19220, 19222]);

    let config = "\
advertise_ip = \"127.0.0.1\"
http_port = 0
asset_port = 19222

[[titles]]
title = \"pes2021\"
ports = { gate = 19220 }
";
    let mut server = Server::start("defaults", config).expect("starts");
    assert!(server.is_running(), "Log:\n{}", server.log);
}

/// `[myclub]` enabled with a game directory that is not an install stops the
/// start, naming the path, instead of serving a myClub with no catalogue.
#[test]
fn a_myclub_game_dir_that_does_not_load_stops_the_start_naming_it() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    let config = "\
advertise_ip = \"127.0.0.1\"
http_port = 0
asset_port = 19232

[[titles]]
title = \"pes2021\"
ports = { gate = 19230 }

[myclub]
enabled = true
game_dir = \"/nonexistent/eFootball PES 2021\"
";
    let err = Server::start("myclub-missing", config)
        .err()
        .expect("refuses to start");
    assert!(err.contains("/nonexistent/eFootball PES 2021"), "{err}");
}

/// `[pes2013] game_dir` naming a directory that is not a PES 2013 install
/// stops the start, naming the archive it could not read, instead of serving
/// Group Completion pages that are always empty.
#[test]
fn a_pes2013_game_dir_that_does_not_load_stops_the_start_naming_it() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    let config = "\
advertise_ip = \"127.0.0.1\"
http_port = 0
asset_port = 19233

[[titles]]
title = \"pes2013\"
ports = { gate = 19231 }

[pes2013]
game_dir = \"/nonexistent/Pro Evolution Soccer 2013\"
";
    let err = Server::start("pes2013-missing", config)
        .err()
        .expect("refuses to start");
    // Windows joins with a backslash, and the error arrives Debug-escaped (doubled).
    assert!(
        err.replace("\\\\", "/")
            .replace('\\', "/")
            .contains("/nonexistent/Pro Evolution Soccer 2013/img/dt04.img"),
        "{err}"
    );
}

/// A title's own ports bind beside its defaults: the binary gate, and the two
/// HTTP services with the title fixed. See `TitleConfig::own_ports`.
#[test]
fn own_ports_bind_beside_the_defaults() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    let ports = [19110u16, 19111, 19180, 19181, 19182];
    require_free(&ports);

    let config = "\
advertise_ip = \"127.0.0.1\"
http_port = 19180
asset_port = 19181

[[titles]]
title = \"pes2013\"
ports = { gate = 19110 }
own_ports = { gate = 19111, asset = 19182 }
";
    let mut server =
        Server::start("own-ports", config).expect("a deployment with own ports starts");
    for port in ports {
        if port == 19181 {
            // The shared asset service binds only for the 2017 and 2021
            // generation; this deployment has neither.
            continue;
        }
        assert!(
            is_listening(port),
            "nothing on {port}. Log:\n{}",
            server.log
        );
    }
    assert!(server.is_running());
    assert!(server.log.contains("own http port"), "Log:\n{}", server.log);
}

/// `http_bind` moves where the HTTP listener binds and leaves the advertised
/// port alone: a host whose port 80 belongs to a reverse proxy runs
/// `http_port = 80` with the listener on loopback.
#[test]
fn the_http_listener_binds_where_http_bind_says_and_advertises_http_port() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    let ports = [19600u16, 19601, 19602];
    require_free(&ports);

    let config = "\
advertise_ip = \"127.0.0.1\"
database = \"\"
http_port = 19600
asset_port = 19600
http_bind = \"127.0.0.1:19601\"

[[titles]]
title = \"pes2013\"
ports = { gate = 19602 }
";
    let server = Server::start("http-bind", config).expect("starts with http_bind");
    assert!(
        is_listening(19601),
        "nothing on the bind. Log:\n{}",
        server.log
    );
    assert!(
        is_free(19600),
        "the advertised port must not be bound. Log:\n{}",
        server.log
    );
    assert!(
        server.log.contains("advertised=19600"),
        "Log:\n{}",
        server.log
    );
    let reply = http_get(19601, "/");
    assert!(reply.starts_with("HTTP/1.1"), "{reply}");
    drop(server);
}

/// A restart reads back what the last process logged, including what it
/// logged and never got into the database.
///
/// The log here holds a PES 2013 player the database does not: a crash after
/// the append and before the projection. The server has to replay that into
/// the database before it seeds the World from it; the other order is what
/// let a restarted server give that player's id to somebody else.
#[test]
fn a_restart_reads_back_what_the_last_process_logged() {
    use pes_world::command::Event;
    use pes_world::ids::{ProfileId, UserId};

    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    require_free(&[19310, 19380]);

    let data = tempfile::tempdir().expect("a temp dir");
    let database = data.path().join("pes.db");
    {
        let log = data.path().join("pes.db.events");
        let (mut wal, _) =
            pes_storage::Wal::open(&log, pes_storage::SyncPolicy::Always).expect("a log");
        let created = Event::ProfileCreated {
            profile: ProfileId(4),
            user: UserId(40),
            name: "kept".into(),
            slot: 0,
        };
        wal.append(&serde_json::to_vec(&created).expect("serialises"))
            .expect("appended");
    }
    let config = format!(
        "advertise_ip = \"127.0.0.1\"\nhttp_port = 19380\ndatabase = '{}'\n\n\
         [[titles]]\ntitle = \"pes2013\"\nports = {{ gate = 19310 }}\n",
        database.display(),
    );

    for run in ["first", "second"] {
        let mut server = Server::start("restart", &config).expect("starts");
        assert!(server.is_running(), "Log:\n{}", server.log);
        let restored = server
            .log
            .lines()
            .find(|l| l.contains("stored state restored"))
            .unwrap_or_else(|| panic!("{run} run restored nothing. Log:\n{}", server.log));
        assert!(restored.contains("profiles=1"), "{run} run: {restored}");
    }

    let db = pes_storage_sqlite::SqliteStorage::open(&database).expect("the database");
    assert_eq!(
        db.profiles_of(40).expect("readable"),
        vec![(4, "kept".to_string(), 0)]
    );
}

/// The default configuration keeps a database, and says nothing about losing
/// players; one that turns it off is told what that costs.
#[test]
fn a_key_value_deployment_without_a_database_is_warned() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    require_free(&[19410, 19480]);

    let config = "\
advertise_ip = \"127.0.0.1\"
http_port = 19480
database = \"\"

[[titles]]
title = \"pes2013\"
ports = { gate = 19410 }
";
    let server = Server::start("no-database", config).expect("starts");
    assert!(
        server.log.contains("database is empty"),
        "no warning for a deployment that keeps nothing. Log:\n{}",
        server.log,
    );
}

/// A crude enough HTTP client to check the web panel actually answers: write
/// the request line by hand, read the whole response, and hand back the
/// status line and the body. Good enough for one request on a socket the
/// server closes right after, which is all this panel's own listener does.
fn http_get(port: u16, path: &str) -> String {
    use std::io::{Read, Write};
    let mut sock = TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        Duration::from_secs(2),
    )
    .expect("connects");
    sock.write_all(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes())
        .expect("writes");
    sock.set_read_timeout(Some(Duration::from_secs(2))).ok();
    let mut buf = Vec::new();
    let _ = sock.read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

/// `config.web` opens the account panel's own listener, and a real request to
/// it gets a real answer - an anonymous visitor to `/` is sent to `/login`,
/// which is the one behaviour a library test cannot see: nothing below
/// `main()` ever binds a socket for it or reads one back.
#[test]
fn the_web_panel_binds_and_answers_a_real_request() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    require_free(&[19510, 19511]);

    let config = "\
advertise_ip = \"127.0.0.1\"
database = \"\"

[web]
port = 19511

[[titles]]
title = \"pes2013\"
ports = { gate = 19510 }
";
    let server = Server::start("web-panel", config).expect("starts with a web panel configured");
    assert!(is_listening(19511), "the web panel's own port did not open");

    let response = http_get(19511, "/");
    assert!(
        response.starts_with("HTTP/1.1 302"),
        "expected a redirect, got:\n{response}"
    );
    assert!(response.contains("Location: /login"), "{response}");

    let login = http_get(19511, "/login");
    assert!(login.starts_with("HTTP/1.1 200"), "{login}");
    assert!(
        login.contains("name=\"csrf\""),
        "the login form must carry a CSRF token:\n{login}"
    );
    drop(server);
}

#[test]
fn the_turn_server_binds_only_when_asked_and_answers_a_real_datagram() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    require_free(&[19520, 19521]);
    let config = "\
advertise_ip = \"127.0.0.1\"
database = \"\"

[turn]
enabled = true
host = \"127.0.0.1\"
bind = \"127.0.0.1\"
port = 19521
relay_port_first = 19530
relay_port_last = 19540

[[titles]]
title = \"pes2013\"
ports = { gate = 19520 }
";
    let server = Server::start("turn", config).expect("starts with a TURN server configured");
    assert!(
        server.log.contains("turn server listening"),
        "{}",
        server.log
    );

    // A STUN Binding request from a bare socket: the cookie, no attributes.
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").expect("a client socket");
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut request = vec![0x00, 0x01, 0x00, 0x00, 0x21, 0x12, 0xa4, 0x42];
    request.extend_from_slice(&[5u8; 12]);
    socket.send_to(&request, "127.0.0.1:19521").unwrap();
    let mut buf = [0u8; 256];
    let (n, _) = socket.recv_from(&mut buf).expect("the TURN port answers");
    assert_eq!(
        &buf[..2],
        &[0x01, 0x01],
        "a Binding success, got {:02x?}",
        &buf[..n]
    );
    drop(server);
}

#[test]
fn the_pes4_pairing_service_binds_only_when_asked_and_pairs_two_players() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    require_free(&[19550, 19551]);
    let config = "\
advertise_ip = \"127.0.0.1\"
database = \"\"

[pes4]
enabled = true
bind = \"127.0.0.1\"
port = 19551
relay_port_first = 19560
relay_port_last = 19569

[[titles]]
title = \"pes2013\"
ports = { gate = 19550 }
";
    let server =
        Server::start("pes4", config).expect("starts with the PES4 pairing service configured");
    assert!(
        server.log.contains("pes4 pairing service listening"),
        "{}",
        server.log
    );

    let ask = |words: &str| {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").expect("a client socket");
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        socket.send_to(words.as_bytes(), "127.0.0.1:19551").unwrap();
        let mut buf = [0u8; 128];
        match socket.recv_from(&mut buf) {
            Ok((n, _)) => String::from_utf8_lossy(&buf[..n]).into_owned(),
            Err(e) => panic!(
                "no answer to {words:?} ({e}). The server printed:\n{}",
                server.log
            ),
        }
    };
    assert_eq!(ask("PAIR1 host startup"), "PAIR1 wait");
    let joiner = ask("PAIR1 join startup");
    assert!(joiner.starts_with("PAIR1 relay 127.0.0.1:1956"), "{joiner}");
    let host = ask("PAIR1 host startup");
    assert!(
        host.starts_with("PAIR1 relay 127.0.0.1:1956") && host != joiner,
        "{host} / {joiner}"
    );
    drop(server);
}

/// Connect to `port` on loopback.
fn connect(port: u16) -> TcpStream {
    TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        Duration::from_secs(2),
    )
    .expect("connects")
}

/// How a connection that has been sent nothing ends up after waiting `wait`:
/// `Some(elapsed)` when the server closed it, `None` when it is still open.
fn closed_within(sock: &mut TcpStream, wait: Duration) -> Option<Duration> {
    use std::io::Read;
    let started = Instant::now();
    sock.set_read_timeout(Some(wait)).ok();
    let mut buf = [0u8; 64];
    match sock.read(&mut buf) {
        Ok(0) => Some(started.elapsed()),
        // A reset is a close too.
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => Some(started.elapsed()),
        _ => None,
    }
}

/// A PES5 deployment on ports clear of every other test, with `limits`
/// spliced in as its `[limits]` table.
fn pes5_with_limits(limits: &str, extra: &str) -> String {
    format!(
        "advertise_ip = \"127.0.0.1\"\ndatabase = \"\"\naccounts_file = \"\"\n{extra}\n\
         [limits]\n{limits}\n\n\
         [[titles]]\ntitle = \"pes5\"\nports = {{ gate = 19610, lobby = 19611, menu = 19612, account = 19613 }}\n"
    )
}

/// A game connection that sends nothing is closed once `game_idle_secs` has
/// passed, on a stateful listener and a stateless one alike, and an HTTP
/// client that never finishes its request is closed after
/// `http_request_secs`. Before, all three were held for ever.
#[test]
fn quiet_connections_are_closed_after_their_timeout() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    require_free(&[19610, 19611, 19612, 19613, 19614]);
    let config = pes5_with_limits(
        "game_idle_secs = 1\nhttp_request_secs = 1",
        "[web]\nport = 19614\n",
    );
    let server = Server::start("idle", &config).expect("starts");

    for port in [19613u16, 19610] {
        let mut sock = connect(port);
        let took = closed_within(&mut sock, Duration::from_secs(6))
            .unwrap_or_else(|| panic!("{port} kept an idle connection open. Log:\n{}", server.log));
        assert!(
            took >= Duration::from_millis(700),
            "{port} closed after {took:?}, before its timeout"
        );
    }

    use std::io::Write;
    let mut web = connect(19614);
    web.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n")
        .expect("writes");
    let took = closed_within(&mut web, Duration::from_secs(6))
        .expect("a half-sent request is not held for ever");
    assert!(took >= Duration::from_millis(700), "closed after {took:?}");
}

/// Past `max_connections_per_ip` a connection is refused and closed, and the
/// listener keeps accepting: once the earlier connections go, the next one is
/// served. A listener that stopped on its first refusal would be the accept
/// loop that ended on its first error, again.
#[test]
fn the_accept_loop_survives_past_a_connection_cap() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    require_free(&[19610, 19611, 19612, 19613]);
    let config = pes5_with_limits("max_connections_per_ip = 2\ngame_idle_secs = 0", "");
    let server = Server::start("cap", &config).expect("starts");

    let mut first = connect(19611);
    let mut second = connect(19611);
    let mut third = connect(19611);
    assert!(
        closed_within(&mut third, Duration::from_secs(2)).is_some(),
        "the third was not refused"
    );
    assert!(
        closed_within(&mut first, Duration::from_millis(300)).is_none(),
        "the first was dropped"
    );
    assert!(
        closed_within(&mut second, Duration::from_millis(300)).is_none(),
        "the second was dropped"
    );
    drop((first, second, third));

    // The server releases a slot when it sees the close, which takes a turn.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let mut again = connect(19611);
        if closed_within(&mut again, Duration::from_millis(300)).is_none() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the listener stopped serving after a refusal. Log:\n{}",
            server.log
        );
    }
}

/// Whether something accepts a connection at `ip:port`.
fn listening_at(ip: [u8; 4], port: u16) -> bool {
    TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::from(ip), port)),
        Duration::from_millis(500),
    )
    .is_ok()
}

/// `bind` puts every listener on that address, and `web.bind` moves the panel
/// alone. Told apart on loopback: a socket bound to 127.0.0.1 does not answer
/// on 127.0.0.2, where one bound to the wildcard would.
#[test]
fn every_listener_binds_the_configured_address() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    require_free(&[19610, 19611, 19612, 19613, 19614]);
    let config = pes5_with_limits(
        "",
        "bind = \"127.0.0.1\"\n[web]\nport = 19614\nbind = \"127.0.0.2\"\n",
    );
    let server = Server::start("bind", &config).expect("starts");

    for port in [19610u16, 19611, 19612, 19613] {
        assert!(
            listening_at([127, 0, 0, 1], port),
            "{port} is not on 127.0.0.1. Log:\n{}",
            server.log
        );
        assert!(
            !listening_at([127, 0, 0, 2], port),
            "{port} answers beyond its bind address"
        );
    }
    assert!(
        listening_at([127, 0, 0, 2], 19614),
        "the panel is not on web.bind. Log:\n{}",
        server.log
    );
    assert!(
        !listening_at([127, 0, 0, 1], 19614),
        "the panel answers beyond web.bind"
    );
}

/// A `bind` that is not an address stops the server at start-up, naming it.
#[test]
fn a_bind_that_is_not_an_address_is_refused_at_startup() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    let config = pes5_with_limits("", "bind = \"not-an-address\"\n");
    let err = Server::start("badbind", &config)
        .err()
        .expect("refuses to start");
    assert!(err.contains("not-an-address"), "{err}");
}

/// Send one PES6-framed packet and read replies until `last` arrives.
fn exchange(port: u16, id: u16, body: &[u8], last: u16) -> Vec<(u16, Vec<u8>)> {
    use std::io::{Read, Write};
    let mut sock = connect(port);
    sock.write_all(&pes_proto::codec::encode(id, 1, body))
        .expect("writes");
    sock.set_read_timeout(Some(Duration::from_secs(3))).ok();
    let mut buf = Vec::new();
    let mut packets: Vec<(u16, Vec<u8>)> = Vec::new();
    let mut chunk = [0u8; 4096];
    while !packets.iter().any(|(id, _)| *id == last) {
        let n = match sock.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        buf.extend_from_slice(&chunk[..n]);
        while let Ok(Some((packet, used))) = pes_proto::codec::decode(&buf, 1 << 16) {
            packets.push((packet.id, packet.body.to_vec()));
            buf.drain(..used);
        }
    }
    packets
}

/// PES 2009 binds its four game ports and its web port, and every one of the
/// game ports answers the gate's server list, since which one the client dials
/// first is not known. A port that bound and answered nothing is the silence
/// this file exists to catch.
#[test]
fn a_pes2009_deployment_answers_the_gate_on_every_port() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    let game = [20010u16, 20020, 20030, 20085];
    require_free(&game);
    require_free(&[19710, 19711]);

    let config = "\
advertise_ip = \"127.0.0.1\"
database = \"\"
accounts_file = \"\"

[[titles]]
title = \"pes2009\"
own_ports = { http = 19710, https = 19711 }
";
    let mut server = Server::start("pes2009", config).expect("a PES 2009 deployment starts");
    for port in game {
        assert!(
            is_listening(port),
            "nothing on {port}. Log:\n{}",
            server.log
        );
        let replies = exchange(port, 0x2005, &[], 0x2004);
        let ids: Vec<u16> = replies.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, vec![0x2002, 0x2003, 0x2004], "port {port}");
        assert_eq!(
            replies[1].1.len(),
            6 * 61,
            "six server-list records on {port}"
        );
    }
    for web in [19710, 19711] {
        assert!(
            is_listening(web),
            "the web port {web} did not open. Log:\n{}",
            server.log
        );
    }
    assert!(server.is_running());
    assert!(
        server.log.contains("titles=pes2009"),
        "Log:\n{}",
        server.log
    );
    assert!(
        server.log.contains("disk-timer"),
        "no caveat. Log:\n{}",
        server.log
    );

    use std::io::{Read, Write};
    let mut sock = connect(19711);
    // The client posts the hex MD5 of the password (READ, `pes2009.exe` 0xea48e0).
    let body = "game_id=alice&game_id_password=e52d98c459819a11775936d8dfbb7929";
    sock.write_all(
        format!(
            "POST /pes09pc/web/konamiid/auth.php HTTP/1.1\r\nHost: pes2009web.winning-eleven.net\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )
    .expect("writes");
    sock.set_read_timeout(Some(Duration::from_secs(3))).ok();
    let mut response = Vec::new();
    let _ = sock.read_to_end(&mut response);
    let response = String::from_utf8_lossy(&response);
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.ends_with("1\nalice\n1\n"), "{response}");
}

/// Send a Unix signal to a running child through the shell's built-in `kill`:
/// this test binary has no signal-sending dependency of its own, and a `kill`
/// program is not always installed (the project's build image has none),
/// while every `sh` has the built-in.
#[cfg(unix)]
fn send_signal(pid: u32, signal: &str) {
    let status = Command::new("sh")
        .arg("-c")
        .arg(format!("kill {signal} {pid}"))
        .status()
        .expect("sh runs");
    assert!(status.success(), "kill {signal} {pid} failed");
}

/// Poll `try_wait` until the child exits or `timeout` passes.
#[cfg(unix)]
fn wait_for_exit(child: &mut Child, timeout: Duration) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Some(status);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `SIGTERM` - what `docker stop` and `systemctl stop` both send - was not
/// handled at all before `ops::next_signal` existed: the process died with no
/// flush and nothing logged. With nobody connected, there is nobody to warn
/// and nothing to wait out (`ops::grace_period` returns zero even with a
/// nonzero configured grace period), so this is the fast path: signal, flush,
/// exit 0, well inside the grace period configured.
// Signals are Unix-only; Windows has no SIGTERM to send a child.
#[cfg(unix)]
#[test]
fn sigterm_flushes_and_exits_cleanly() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    require_free(&[19720, 19721, 19722, 19723]);
    let config = "advertise_ip = \"127.0.0.1\"\ndatabase = \"\"\naccounts_file = \"\"\n\
         shutdown_grace_secs = 30\n\n\
         [[titles]]\ntitle = \"pes5\"\nports = { gate = 19720, lobby = 19721, menu = 19722, account = 19723 }\n";
    let mut server = Server::start("sigterm", config).expect("starts");
    assert!(server.is_running());

    send_signal(server.child.id(), "-TERM");
    let status = wait_for_exit(&mut server.child, Duration::from_secs(10))
        .unwrap_or_else(|| panic!("did not exit within 10s of SIGTERM. Log:\n{}", server.log));
    assert!(
        status.success(),
        "exited with {status:?}. Log:\n{}",
        server.log
    );
}

/// A `SIGINT` (Ctrl-C) takes the same graceful path as `SIGTERM`. The
/// distinction between the two only matters for `ops::exit_at_once_on_a_second_signal`'s
/// exit code, covered at the unit level in `crates/pes-server/src/ops.rs`
/// (`grace_period`'s tests) rather than here: forcing the *first* shutdown to
/// still be waiting when a second signal arrives needs a player actually
/// mid-match, which this harness has no fixture for, and racing a second
/// `kill` against a shutdown with nothing to wait for (nobody connected, an
/// empty database) is not a reliable test of anything - both orders are
/// correct outcomes for that case.
#[cfg(unix)]
#[test]
fn sigint_also_flushes_and_exits_cleanly() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    require_free(&[19724, 19725, 19726, 19727]);
    let config = "advertise_ip = \"127.0.0.1\"\ndatabase = \"\"\naccounts_file = \"\"\n\n\
         [[titles]]\ntitle = \"pes5\"\nports = { gate = 19724, lobby = 19725, menu = 19726, account = 19727 }\n";
    let mut server = Server::start("sigint", config).expect("starts");
    assert!(server.is_running());

    send_signal(server.child.id(), "-INT");
    let status = wait_for_exit(&mut server.child, Duration::from_secs(10))
        .unwrap_or_else(|| panic!("did not exit within 10s of SIGINT. Log:\n{}", server.log));
    assert!(
        status.success(),
        "exited with {status:?}. Log:\n{}",
        server.log
    );
}

/// One request frame as a client builds it: the inner header and MessagePack
/// map, Blowfish, then the 0x0060 frame.
fn gate_frame(fields: &[(&str, &str)]) -> Vec<u8> {
    use pes_proto::{codec, kv2021, Framing, KvMessage, LoginCipher};
    let mut message = KvMessage::new();
    message.set_num("rqid", 1);
    message.set_text("svrtype", "GATE");
    message.set_text("client", "NETCLIENT");
    message.set_text("lang", "US");
    for (key, value) in fields {
        message.set_text(key, value);
    }
    let mut body = kv2021::encode_body(&message);
    LoginCipher::pes2013_shared()
        .encrypt(&mut body)
        .expect("block aligned");
    codec::encode_with(&Framing::PES2021, 0x0060, 1, &body)
}

/// Read one reply, whole or split across chunk frames, and return its
/// inflated MessagePack bytes.
fn read_reply(sock: &mut TcpStream) -> Vec<u8> {
    use pes_era_keyvalue::envelope::{chunk_slice, Chunk};
    use pes_proto::{codec, kv2021, Framing, LoginCipher};
    use std::io::Read;
    sock.set_read_timeout(Some(Duration::from_secs(10))).ok();
    let mut buf = Vec::new();
    let mut slices: Vec<u8> = Vec::new();
    let mut first: Option<(u32, [u8; 4], u8)> = None;
    loop {
        while let Ok(Some((packet, used))) = codec::decode_with(&buf, &Framing::PES2021, 1 << 20) {
            buf.drain(..used);
            let mut body = packet.body;
            LoginCipher::pes2013_shared()
                .decrypt(&mut body)
                .expect("block aligned");
            let Some(kind) = Chunk::of(packet.id) else {
                return kv2021::unwrap_body(&body).expect("inner header").0;
            };
            let (slice, total) = chunk_slice(kind, &body).expect("a whole chunk");
            if kind == Chunk::First {
                first = Some((
                    total.expect("a first chunk names its total"),
                    [body[8], body[9], body[10], body[11]],
                    body[12],
                ));
            }
            slices.extend_from_slice(slice);
            if kind == Chunk::Last {
                let (stored, inflated, flag) = first.expect("a first chunk came first");
                let mut inner = stored.to_be_bytes().to_vec();
                inner.extend_from_slice(&inflated);
                inner.push(flag);
                inner.extend_from_slice(&slices);
                return kv2021::unwrap_body(&inner).expect("inner header").0;
            }
        }
        let mut chunk = [0u8; 4096];
        let n = sock.read(&mut chunk).expect("a reply within the timeout");
        assert!(n > 0, "closed before a reply. Got {} bytes", buf.len());
        buf.extend_from_slice(&chunk[..n]);
    }
}

/// Send CMD_GET_URLLIST on a connection that opened as `opening` and say
/// which title prefixes the url list carries. The list is how a connection's
/// identified title shows on the wire: each title's urls sit under its own
/// prefix.
fn url_prefixes_after(port: u16, opening: &[(&str, &str)]) -> Vec<&'static str> {
    use std::io::Write;
    let mut sock = connect(port);
    let mut svrlist = vec![("msgid", "CMD_GET_SVRLIST")];
    svrlist.extend_from_slice(opening);
    sock.write_all(&gate_frame(&svrlist)).expect("sends");
    read_reply(&mut sock);
    let mut urllist = vec![("msgid", "CMD_GET_URLLIST")];
    urllist.extend_from_slice(opening);
    sock.write_all(&gate_frame(&urllist)).expect("sends");
    let reply = read_reply(&mut sock);
    let has = |needle: &str| reply.windows(needle.len()).any(|w| w == needle.as_bytes());
    [
        "/pes2016/",
        "/pes2017/",
        "/pes2018/",
        "/pes2019/",
        "/pes2020/",
    ]
    .into_iter()
    .filter(|prefix| has(prefix))
    .collect()
}

/// Several titles that dial one gate port are served by one listener, bound
/// once, and each connection is identified by the build in its first request.
///
/// The ports are clear of every other test. The deployment is the two groups
/// of the reference deployment: PES 2015 and PES 2016 on one gate, PES 2017 to PES
/// 2021 on another.
#[test]
fn a_shared_gate_binds_once_and_serves_every_title_of_its_group() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mut ports = vec![
        19300u16, 19301, 19302, 19303, 19310, 19311, 19312, 19313, 19398, 19399,
    ];
    for base in [19314u16, 19320, 19330, 19340] {
        ports.extend(base..base + 5);
    }
    require_free(&ports);
    let config = "\
advertise_ip = \"127.0.0.1\"
http_port = 19398
asset_port = 19399

[gate_detect]
peek_secs = 1

[[titles]]
title = \"pes2015\"
ports = { gate = 19300, account = 19301, menu = 19302, chat = 19303 }
serve_server_list = true
gate_default = true

[[titles]]
title = \"pes2016\"
ports = { gate = 19300, account = 19311, menu = 19312, chat = 19313 }
serve_server_list = true

[[titles]]
title = \"pes2017\"
ports = { gate = 19310, account = 19314, menu = 19315, lobby = 19316, chat = 19317, matching = 19318 }
serve_server_list = true

[[titles]]
title = \"pes2018\"
ports = { gate = 19310, account = 19320, menu = 19321, lobby = 19322, chat = 19323, matching = 19324 }
serve_server_list = true

[[titles]]
title = \"pes2019\"
ports = { gate = 19310, account = 19330, menu = 19331, lobby = 19332, chat = 19333, matching = 19334 }
serve_server_list = true

[[titles]]
title = \"pes2020\"
ports = { gate = 19310, account = 19340, menu = 19341, lobby = 19342, chat = 19343, matching = 19344 }
serve_server_list = true

[[titles]]
title = \"pes2021\"
ports = { gate = 19310 }
serve_server_list = true
gate_default = true
";
    let server = Server::start("shared-gate", config).expect("a shared gate starts");
    assert!(!server.log.contains(" ERROR "), "Log:\n{}", server.log);
    for gate in [19300u16, 19310] {
        let listening = server
            .log
            .lines()
            .filter(|l| l.contains("listening") && l.contains(&format!("port={gate} ")))
            .count();
        assert_eq!(
            listening, 1,
            "port {gate} is bound once. Log:\n{}",
            server.log
        );
        let announced = server
            .log
            .lines()
            .filter(|l| {
                l.contains("one gate listener for several titles")
                    && l.contains(&format!("port={gate} "))
            })
            .count();
        assert_eq!(announced, 1, "Log:\n{}", server.log);
    }

    // PES 2018 to PES 2020 by their builds (OBSERVED values).
    for (patch, dlc, prefix) in [
        ("1.05.02", "4.01", "/pes2018/"),
        ("1.06.00", "6.00", "/pes2019/"),
        ("1.08.01", "8.00", "/pes2020/"),
        ("1.04.01", "3.00", "/pes2017/"),
    ] {
        let seen = url_prefixes_after(19310, &[("patch_version", patch), ("dlc_version", dlc)]);
        assert_eq!(seen, vec![prefix], "build {patch}. Log:\n{}", server.log);
    }
    // PES 2021's urls carry no prefix.
    let seen = url_prefixes_after(
        19310,
        &[("patch_version", "1.07.02"), ("dlc_version", "7.00")],
    );
    assert!(seen.is_empty(), "{seen:?}");

    // PES 2015 and PES 2016 report one patch and are split by the data pack.
    let sixteen = url_prefixes_after(
        19300,
        &[("patch_version", "1.01.00"), ("dlc_version", "0.00")],
    );
    let fifteen = url_prefixes_after(
        19300,
        &[("patch_version", "1.01.00"), ("dlc_version", "1.00")],
    );
    assert!(sixteen.contains(&"/pes2016/"), "{sixteen:?}");
    assert!(!fifteen.contains(&"/pes2016/"), "{fifteen:?}");

    // A connection that says nothing for longer than the peek time is the
    // configured default (PES 2021 here), not left hanging. This address has
    // by now been seen as four titles within the race window, so it is also
    // the race fallback.
    {
        use std::io::Write;
        let mut sock = connect(19310);
        std::thread::sleep(Duration::from_millis(1500));
        sock.write_all(&gate_frame(&[
            ("msgid", "CMD_GET_URLLIST"),
            ("patch_version", "9.99.99"),
        ]))
        .expect("sends");
        let reply = read_reply(&mut sock);
        let has = |needle: &str| reply.windows(needle.len()).any(|w| w == needle.as_bytes());
        assert!(
            !has("/pes2018/") && !has("/pes2020/"),
            "the default is PES 2021"
        );
    }
}

/// A hosts-file deployment puts the discovery and asset services on one port
/// (80 in the field). They are one listener, bound once, and PES 2013 alone
/// is enough to bring the asset routes up.
#[test]
fn discovery_and_assets_share_one_http_port() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    require_free(&[19390, 19391, 19392, 19393]);
    let config = "\
advertise_ip = \"127.0.0.1\"
http_port = 19390
asset_port = 19390

[[titles]]
title = \"pes2013\"
ports = { gate = 19391, account = 19392, menu = 19393 }
serve_server_list = true
";
    let server = Server::start("shared-http", config).expect("starts with one http port");
    assert!(!server.log.contains(" ERROR "), "Log:\n{}", server.log);
    assert!(is_listening(19390), "Log:\n{}", server.log);
    let reply = http_get(19390, "/eula/pes");
    assert!(
        reply.starts_with("HTTP/1.1 200") || reply.starts_with("HTTP/1.0 200"),
        "{reply}"
    );
}

/// Connect to `port` on loopback from the loopback address `source`, so one
/// test can play several players the server sees as different addresses.
fn connect_from(source: u8, port: u16) -> TcpStream {
    use socket2::{Domain, Socket, Type};
    let sock = Socket::new(Domain::IPV4, Type::STREAM, None).expect("socket");
    sock.bind(&SocketAddr::from((Ipv4Addr::new(127, 0, 0, source), 0)).into())
        .expect("binds a loopback source address");
    sock.connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)).into(),
        Duration::from_secs(2),
    )
    .expect("connects");
    sock.into()
}

/// A request frame in the key-value era's outer framing with `body` written in
/// `kind`, and the kind of the first reply frame the server sends back.
fn key_value_request(
    sock: &mut TcpStream,
    kind: pes_service_gate::service_detect::BodyKind,
) -> Option<pes_service_gate::service_detect::BodyKind> {
    use pes_proto::{codec, kv2021, Framing, KvMessage, LoginCipher};
    use pes_service_gate::service_detect::BodyKind;
    use std::io::{Read, Write};
    let mut message = KvMessage::new();
    message.set_num("rqid", 1);
    message.set_text("svrtype", "ACCOUNT");
    let mut body = match kind {
        BodyKind::Text => {
            message.set_text("msg", "CMD_GET_SVRTIME");
            message.to_inner_body(0)
        }
        BodyKind::Json => {
            message.set_text("msgid", "CMD_GET_SVRTIME");
            kv2021::encode_body_json(&message)
        }
        BodyKind::MessagePack => {
            message.set_text("msgid", "CMD_GET_SVRTIME");
            kv2021::encode_body(&message)
        }
    };
    LoginCipher::pes2013_shared()
        .encrypt(&mut body)
        .expect("block aligned");
    sock.write_all(&codec::encode_with(&Framing::PES2013, 0x0060, 1, &body))
        .expect("sends");
    sock.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let mut buf = Vec::new();
    loop {
        if let Ok(Some((packet, _))) = codec::decode_with(&buf, &Framing::PES2013, 1 << 20) {
            let mut plain = packet.body;
            LoginCipher::pes2013_shared().decrypt(&mut plain).ok()?;
            let (payload, _) = kv2021::unwrap_body(&plain).ok()?;
            return match payload.first()? {
                b'{' => Some(BodyKind::Json),
                0x80..=0x8f | 0xde | 0xdf => Some(BodyKind::MessagePack),
                _ => Some(BodyKind::Text),
            };
        }
        let mut chunk = [0u8; 4096];
        match sock.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
}

/// The fixed-binary `0x3050` request and the length of the `0x3052` it is
/// answered with: PES6's reply carries the server's date (75 bytes), PES5's is
/// 71 zero bytes (`crates/pes-era-fixedbinary/src/login.rs`), so the length
/// says which title's profile answered.
fn fixed_3052_len(sock: &mut TcpStream) -> Option<usize> {
    use std::io::{Read, Write};
    sock.write_all(&pes_proto::codec::encode(0x3050, 1, &[]))
        .expect("sends");
    sock.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let mut buf = Vec::new();
    loop {
        if let Ok(Some((packet, _))) = pes_proto::codec::decode(&buf, 1 << 16) {
            return (packet.id == 0x3052).then_some(packet.body.len());
        }
        let mut chunk = [0u8; 1024];
        match sock.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
}

/// Account, menu, lobby and chat are one port each for every title, across
/// eras. Each is bound once, and a connection is served as the title its own
/// first frame names (the framing key and body format) or, where the frame
/// does not say, as the title of the gate the same address dialled.
#[test]
fn shared_service_ports_bind_once_and_serve_each_connection_as_its_own_title() {
    use pes_service_gate::service_detect::BodyKind;
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    let shared = [19610u16, 19611, 19612, 19613];
    let gates = [19600u16, 19601, 19602, 19603, 19604, 19605];
    let mut wanted = shared.to_vec();
    wanted.extend(gates);
    wanted.extend([19698, 19699]);
    require_free(&wanted);
    let config = "\
advertise_ip = \"127.0.0.1\"
http_port = 19698
asset_port = 19699
database = \"\"
accounts_file = \"\"

[gate_detect]
peek_secs = 1

[[titles]]
title = \"pes5\"
ports = { gate = 19600, account = 19610, menu = 19611, lobby = 19612 }

[[titles]]
title = \"pes6\"
ports = { gate = 19601, account = 19610, menu = 19611, lobby = 19612 }

[[titles]]
title = \"pes2010\"
ports = { gate = 19602, account = 19610, menu = 19611, lobby = 19612, chat = 19613 }
serve_server_list = true

[[titles]]
title = \"pes2012\"
ports = { gate = 19603, account = 19610, menu = 19611, chat = 19613 }
serve_server_list = true

[[titles]]
title = \"pes2014\"
ports = { gate = 19604, account = 19610, menu = 19611, chat = 19613 }
serve_server_list = true

[[titles]]
title = \"pes2015\"
ports = { gate = 19605, account = 19610, menu = 19611, chat = 19613 }
serve_server_list = true
";
    let server = Server::start("shared-service", config).expect("shared service ports start");
    assert!(!server.log.contains(" ERROR "), "Log:\n{}", server.log);
    for port in shared {
        let listening = server
            .log
            .lines()
            .filter(|l| l.contains("listening") && l.contains(&format!("port={port} ")))
            .count();
        assert_eq!(
            listening, 1,
            "port {port} is bound once. Log:\n{}",
            server.log
        );
        let announced = server
            .log
            .lines()
            .filter(|l| {
                l.contains("listener for several titles") && l.contains(&format!("port={port} "))
            })
            .count();
        assert_eq!(announced, 1, "port {port}. Log:\n{}", server.log);
    }

    // Fixed-binary: the frame says "fixed-binary" and the gate the address
    // dialled says which title. PES5 and PES6 answer 0x3050 differently.
    drop(connect_from(11, 19600));
    assert_eq!(
        fixed_3052_len(&mut connect_from(11, 19610)),
        Some(71),
        "PES5. Log:\n{}",
        server.log
    );
    drop(connect_from(12, 19601));
    assert_eq!(
        fixed_3052_len(&mut connect_from(12, 19610)),
        Some(75),
        "PES6. Log:\n{}",
        server.log
    );
    // The same answer on the lobby port, which is a different role of the
    // same two titles.
    assert_eq!(
        fixed_3052_len(&mut connect_from(12, 19612)),
        Some(75),
        "PES6 on the lobby port"
    );

    // Key-value: the body format names PES 2014 outright; the others follow
    // their gate. One reply in each format, from the one port.
    assert_eq!(
        key_value_request(&mut connect_from(13, 19610), BodyKind::Json),
        Some(BodyKind::Json),
        "PES 2014. Log:\n{}",
        server.log
    );
    drop(connect_from(14, 19603));
    assert_eq!(
        key_value_request(&mut connect_from(14, 19610), BodyKind::Text),
        Some(BodyKind::Text),
        "PES 2012. Log:\n{}",
        server.log
    );
    drop(connect_from(15, 19605));
    assert_eq!(
        key_value_request(&mut connect_from(15, 19611), BodyKind::MessagePack),
        Some(BodyKind::MessagePack),
        "PES 2015. Log:\n{}",
        server.log
    );
    drop(server);
}

/// PES6 beside a key-value title whose chat sits on 20203 starts. The implicit
/// WE2007 login used to bind 20203 a second time and stop the process with
/// "address already in use".
#[test]
fn pes6_and_a_chat_title_share_20203_without_a_we2007_entry() {
    let _guard = port_lock().lock().unwrap_or_else(|e| e.into_inner());
    require_free(&[10881, 15010, 20200, 20201, 20202, 20203]);

    let mut server = Server::start(
        "pes6-and-2013-shared",
        "advertise_ip = \"127.0.0.1\"\n\n\
         [[titles]]\ntitle = \"pes6\"\nports = { gate = 10881, account = 20202, menu = 20201, lobby = 20200 }\n\n\
         [[titles]]\ntitle = \"pes2013\"\nports = { gate = 15010, account = 20202, menu = 20201, chat = 20203 }\n",
    )
    .expect("PES6 and PES 2013 on the shared service ports start");

    for port in [10881u16, 15010, 20200, 20201, 20202, 20203] {
        assert!(
            is_listening(port),
            "nothing on {port}. Log:\n{}",
            server.log
        );
    }
    assert!(server.is_running());
}
