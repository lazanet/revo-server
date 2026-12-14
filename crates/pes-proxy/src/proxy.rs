//! Connection pumping and observation.
//!
//! The proxy forwards bytes verbatim and decodes a copy for the corpus. Decoding
//! is strictly an observer: a codec bug or an unexpected packet degrades the
//! capture, never the session being captured. That property is what makes it safe
//! to run this against a live server while real players are on it.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use anyhow::Context;
use pes_era_fixedbinary::ids;
use pes_proto::{ports, Decoder};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::corpus::{to_hex, Anomaly, CorpusWriter, Dir, Entry, RawChunk, Record};

#[derive(Clone)]
pub struct ProxyContext {
    pub corpus: CorpusWriter,
    pub started: Instant,
    pub conn_counter: Arc<AtomicU64>,
    /// `None` puts the proxy in sink mode: accept and record, never forward.
    pub upstream_host: Option<String>,
    /// Record bytes verbatim instead of decoding them.
    pub raw: bool,
}

impl ProxyContext {
    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }
}

/// Accept loop for one proxied port.
pub async fn listen(ctx: ProxyContext, listen_addr: String, port: u16) -> anyhow::Result<()> {
    let bind = format!("{listen_addr}:{port}");
    let listener = TcpListener::bind(&bind)
        .await
        .with_context(|| format!("binding {bind}"))?;
    tracing::info!(
        port,
        service = ports::service_name(port),
        "listening on {bind}"
    );

    loop {
        let (client, peer) = match listener.accept().await {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(port, "accept failed: {e}");
                continue;
            }
        };
        let ctx = ctx.clone();
        tokio::spawn(async move {
            let conn = ctx.conn_counter.fetch_add(1, Ordering::Relaxed);
            tracing::info!(conn, port, %peer, "client connected");
            if let Err(e) = handle_connection(ctx, client, port, conn).await {
                tracing::info!(conn, port, "connection closed: {e}");
            } else {
                tracing::info!(conn, port, "connection closed");
            }
        });
    }
}

async fn handle_connection(
    ctx: ProxyContext,
    client: TcpStream,
    port: u16,
    conn: u64,
) -> anyhow::Result<()> {
    let _ = client.set_nodelay(true);

    let Some(host) = ctx.upstream_host.clone() else {
        // Sink mode. Record what the client sends and never reply. The client will
        // eventually give up, which is expected: the point is to capture its
        // opening requests when no server exists to answer them.
        let (client_rd, client_wr) = client.into_split();
        return pump(ctx, conn, port, Dir::C2s, client_rd, tokio::io::sink())
            .await
            .and({
                let _: () = drop(client_wr);
                Ok(())
            });
    };

    let upstream_addr = format!("{host}:{port}");
    let server = TcpStream::connect(&upstream_addr)
        .await
        .with_context(|| format!("connecting upstream {upstream_addr}"))?;

    // Disable Nagle so the capture reflects the timing the client and server
    // actually produced rather than the proxy's buffering.
    let _ = server.set_nodelay(true);

    let (client_rd, client_wr) = client.into_split();
    let (server_rd, server_wr) = server.into_split();

    let c2s = pump(ctx.clone(), conn, port, Dir::C2s, client_rd, server_wr);
    let s2c = pump(ctx, conn, port, Dir::S2c, server_rd, client_wr);

    // Either direction closing ends the session, which matches how the game
    // behaves and keeps captures aligned to a single session boundary.
    tokio::select! {
        r = c2s => r,
        r = s2c => r,
    }
}

/// Copy one direction, recording what passes through.
async fn pump<R, W>(
    ctx: ProxyContext,
    conn: u64,
    port: u16,
    dir: Dir,
    mut src: R,
    mut dst: W,
) -> anyhow::Result<()>
where
    R: AsyncReadExt + Unpin,
    W: AsyncWriteExt + Unpin,
{
    let service = ports::service_name(port).to_string();
    let mut decoder = Decoder::default();
    let mut buf = vec![0u8; 16 * 1024];

    loop {
        let n = src.read(&mut buf).await?;
        if n == 0 {
            let _ = dst.shutdown().await;
            return Ok(());
        }

        // Forward first. Observation must never delay or gate traffic.
        dst.write_all(&buf[..n]).await?;

        if ctx.raw {
            ctx.corpus.submit(Entry::Raw(RawChunk {
                seq: 0, // assigned by the writer
                t_ms: ctx.now_ms(),
                conn,
                port,
                dir,
                len: n,
                bytes: to_hex(&buf[..n]),
            }));
            continue;
        }

        decoder.feed(&buf[..n]);
        loop {
            match decoder.next_packet() {
                Ok(Some(pkt)) => {
                    ctx.corpus.submit(Entry::Packet(Record {
                        seq: 0, // assigned by the writer
                        t_ms: ctx.now_ms(),
                        conn,
                        port,
                        service: service.clone(),
                        dir,
                        id: format!("0x{:04x}", pkt.id),
                        // Named against the fixed-binary era's table. The proxy records
                        // whatever it is pointed at, so a key-value-era capture
                        // gets its outer envelope named and its command name
                        // stays inside the encrypted body, where the corpus
                        // tooling decrypts it.
                        id_name: ids::name(pkt.id).to_string(),
                        count: pkt.count,
                        len: pkt.body.len(),
                        body: to_hex(&pkt.body),
                    }));
                }
                Ok(None) => break,
                Err(e) => {
                    // The decoder cannot resynchronize mid-stream, so record the
                    // failure and stop observing this direction. Forwarding
                    // continues regardless.
                    ctx.corpus.submit(Entry::Anomaly(Anomaly {
                        seq: 0,
                        t_ms: ctx.now_ms(),
                        conn,
                        port,
                        dir,
                        error: e.to_string(),
                    }));
                    tracing::warn!(conn, port, ?dir, "decode failed, observation stopped: {e}");
                    return copy_remaining(src, dst).await;
                }
            }
        }
    }
}

/// Forward the rest of a direction without decoding it.
async fn copy_remaining<R, W>(mut src: R, mut dst: W) -> anyhow::Result<()>
where
    R: AsyncReadExt + Unpin,
    W: AsyncWriteExt + Unpin,
{
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let n = src.read(&mut buf).await?;
        if n == 0 {
            let _ = dst.shutdown().await;
            return Ok(());
        }
        dst.write_all(&buf[..n]).await?;
    }
}
