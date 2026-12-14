//! The news service as a standalone listener.
//!
//! Exists so the service can be benchmarked on its own rather than only asserted
//! about. It is the smallest complete thing this project serves.
//!
//! Not a deployment entry point. A real one binds several services and wires
//! storage and identity; this binds one and holds an empty World.

use std::env;

use pes_proto::{Title, DEFAULT_MAX_BODY};
use pes_runtime::runtime::{read_loop, register, write_loop, Runtime, RuntimeHandle};
use pes_service_gate::{NewsConfig, NewsItem, NewsProfile, SystemClock};
use pes_world::{ConnId, World};
use tokio::net::TcpListener;

fn profile() -> NewsProfile<SystemClock> {
    // Matches the recorded sessions' configuration, so the reply is the same size
    // across runs.
    let config = NewsConfig::single_host(Title::Pes6, "127.0.0.1", "Rust", 20200, 20201, 20202)
        .with_news(vec![NewsItem::new(
            "SYSTEM",
            "Benchmark instance. See docs/load-testing.md.",
        )]);
    NewsProfile::new(Title::Pes6, config, SystemClock)
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let port: u16 = env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(11881);

    let listener = TcpListener::bind(("127.0.0.1", port)).await.expect("bind");
    let (mut rt, handle) = Runtime::new(World::new([]), profile(), 1024);
    tokio::spawn(async move { rt.run().await });

    println!(
        "news service on 127.0.0.1:{port}, pid {}",
        std::process::id()
    );

    let mut next = 1u64;
    loop {
        let (sock, _) = pes_service_gate::net::accept(&listener, "news").await;
        sock.set_nodelay(true).ok();
        let conn = ConnId(next);
        next += 1;
        let h: RuntimeHandle = handle.clone();
        tokio::spawn(async move {
            let Some(rx) = register(&h, conn).await else {
                return;
            };
            let (rd, wr) = sock.into_split();
            tokio::spawn(write_loop(wr, rx));
            read_loop(rd, conn, &profile(), &h, DEFAULT_MAX_BODY).await;
        });
    }
}
