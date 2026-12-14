//! Recording proxy for PES5 / PES6 lobby traffic.
//!
//! Sits between a real game client and a server, forwards traffic
//! untouched, and writes every decoded packet to a JSONL corpus. That corpus is
//! the specification the Rust server is tested against; see
//! `docs/architecture-review.md` section 10.
//!
//! Point the client at this proxy the same way it would be pointed at a server,
//! through the hosts file, DNS, or executable patching.

mod corpus;
mod proxy;

use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use std::time::Instant;

use clap::Parser;
use pes_proto::ports;

#[derive(Parser, Debug)]
#[command(
    name = "pes-proxy",
    about = "Recording MITM proxy for PES5/PES6 lobby traffic"
)]
struct Args {
    /// Upstream server hostname or address to forward to.
    ///
    /// Omit for sink mode, which accepts and records without forwarding. That is
    /// the only way to capture a title whose servers are gone: there is nothing to
    /// forward to, so the client's requests are all that can be observed.
    #[arg(long)]
    upstream: Option<String>,

    /// Address to listen on.
    #[arg(long, default_value = "0.0.0.0")]
    listen: String,

    /// Ports to proxy. Defaults to every known service port.
    #[arg(long, value_delimiter = ',')]
    ports: Option<Vec<u16>>,

    /// Corpus output path. Appended to, so repeated runs accumulate.
    #[arg(long, default_value = "corpus.jsonl")]
    out: PathBuf,

    /// Record bytes verbatim, applying no framing at all.
    ///
    /// The default decodes against the fixed-binary era's framing, which is
    /// right for PES5 and PES6 and wrong for any title whose framing is still
    /// an open question: the decoder cannot resynchronize, so one bad guess
    /// stops observation for the rest of the connection and the capture goes
    /// silently empty. Raw mode records every byte and decides nothing.
    #[arg(long)]
    raw: bool,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "pes_proxy=info".into()),
        )
        .init();

    let args = Args::parse();
    let ports: Vec<u16> = args.ports.unwrap_or_else(|| ports::ALL.to_vec());

    let (corpus, writer) = corpus::CorpusWriter::spawn(&args.out).await?;
    tracing::info!("recording to {}", args.out.display());
    if args.raw {
        tracing::info!("raw mode: recording verbatim bytes, no framing applied");
    }

    let ctx = proxy::ProxyContext {
        corpus,
        started: Instant::now(),
        conn_counter: Arc::new(AtomicU64::new(1)),
        upstream_host: args.upstream.clone(),
        raw: args.raw,
    };

    let mut listeners = Vec::new();
    for port in ports {
        let ctx = ctx.clone();
        let listen = args.listen.clone();
        listeners.push(tokio::spawn(async move {
            if let Err(e) = proxy::listen(ctx, listen, port).await {
                tracing::error!(port, "listener failed: {e}");
            }
        }));
    }

    match &args.upstream {
        Some(h) => tracing::info!("forwarding to {h}"),
        None => tracing::warn!(
            "sink mode: accepting and recording without forwarding.              Only client-to-server traffic will be captured."
        ),
    }
    wait_for_shutdown().await;
    tracing::info!("shutting down, flushing corpus");

    for l in listeners {
        l.abort();
    }
    // Dropping the context drops the last writer handle, which ends the writer
    // task and flushes the file.
    drop(ctx);
    let _ = writer.await;
    Ok(())
}

/// Wait for either SIGINT or SIGTERM.
///
/// SIGTERM matters as much as SIGINT here: it is what a service manager and a
/// process kill both send, and a capture truncated at shutdown is expensive to
/// reproduce.
async fn wait_for_shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = match signal(SignalKind::terminate()) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("cannot listen for SIGTERM: {e}");
                let _ = tokio::signal::ctrl_c().await;
                return;
            }
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
