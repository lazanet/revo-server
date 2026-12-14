//! Accepting TCP connections in a way a listener survives.
//!
//! Shared by every TCP listener in `pes-server` and by this crate's own HTTP
//! listener, because each of them had the same loop and the same flaw: the
//! first error from `accept` ended it. `accept` fails for reasons that say
//! nothing about the listener - the process is out of file descriptors
//! (`EMFILE`), a client reset its connection before it was taken off the queue
//! (`ECONNABORTED`) - and a listener that stops on one of them stays stopped
//! for the life of the process, with every later client refused.

use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{Instant, Sleep};

use crate::limit::{ConnectionLimits, ConnectionPermit, LogThrottle};

/// How long to wait after an error that means the process is out of a
/// resource. **Chosen**: retrying at once spins a core without freeing
/// anything, and a tenth of a second is short next to any client's connect
/// timeout.
const EXHAUSTED_BACKOFF: Duration = Duration::from_millis(100);

/// How long to wait after any other error. **Chosen**: short, because these
/// are about one connection, and nonzero so that an error that repeats forever
/// cannot spin.
const TRANSIENT_BACKOFF: Duration = Duration::from_millis(5);

/// Accept errors are logged at most this often. **Chosen.**
static ACCEPT_ERRORS: LogThrottle = LogThrottle::new(Duration::from_secs(10));

/// The next connection on `listener`. Never fails: errors are logged,
/// rate-limited, and waited out.
pub async fn accept(listener: &TcpListener, service: &str) -> (TcpStream, SocketAddr) {
    accept_with(|| listener.accept(), service).await
}

async fn accept_with<T, F, Fut>(mut next: F, service: &str) -> T
where
    F: FnMut() -> Fut,
    Fut: Future<Output = io::Result<T>>,
{
    loop {
        match next().await {
            Ok(accepted) => return accepted,
            Err(e) => {
                let exhausted = is_exhaustion(&e);
                if let Some(held_back) = ACCEPT_ERRORS.ready() {
                    tracing::warn!(
                        service,
                        error = %e,
                        held_back,
                        "accept failed; the listener keeps running",
                    );
                }
                tokio::time::sleep(if exhausted {
                    EXHAUSTED_BACKOFF
                } else {
                    TRANSIENT_BACKOFF
                })
                .await;
            }
        }
    }
}

/// Refusals are logged at most this often. **Chosen.**
static REFUSALS: LogThrottle = LogThrottle::new(Duration::from_secs(10));

/// Count a just-accepted connection against `limits`, or refuse it.
///
/// A refused connection is closed by the caller dropping it, without a byte:
/// none of the protocols served here has a way to say "busy" that every
/// client reads, and a closed socket is what a client already handles.
pub fn admit(
    limits: &Arc<ConnectionLimits>,
    peer: SocketAddr,
    service: &str,
) -> Option<ConnectionPermit> {
    match limits.try_admit(peer.ip()) {
        Ok(permit) => Some(permit),
        Err(why) => {
            if let Some(held_back) = REFUSALS.ready() {
                tracing::warn!(service, peer = %peer.ip(), held_back, "connection refused: {why}");
            }
            None
        }
    }
}

/// When a connection last moved a byte in either direction, shared by its
/// read and write halves.
#[derive(Clone, Debug)]
pub struct Activity {
    start: Instant,
    last_ms: Arc<AtomicU64>,
}

impl Activity {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
            last_ms: Arc::new(AtomicU64::new(0)),
        }
    }

    fn touch(&self) {
        let ms = self.start.elapsed().as_millis() as u64;
        self.last_ms.fetch_max(ms, Ordering::Relaxed);
    }

    fn last(&self) -> Instant {
        self.start + Duration::from_millis(self.last_ms.load(Ordering::Relaxed))
    }
}

impl Default for Activity {
    fn default() -> Self {
        Self::new()
    }
}

/// A read half that fails with `TimedOut` once its connection has been silent
/// in both directions for `timeout`. A zero timeout never fires.
///
/// Fails the read rather than closing anything itself, so whatever owns the
/// read loop ends the connection the way it ends one the client closed.
pub struct IdleRead<R> {
    inner: R,
    activity: Activity,
    timeout: Duration,
    hold: Option<Hold>,
    sleep: Pin<Box<Sleep>>,
}

/// Asked when the silence limit is reached: true means the connection is
/// legitimately quiet (a match is being played) and the limit starts over.
pub type Hold = std::sync::Arc<dyn Fn() -> bool + Send + Sync>;

impl<R> IdleRead<R> {
    pub fn new(inner: R, activity: Activity, timeout: Duration) -> Self {
        Self::with_hold(inner, activity, timeout, None)
    }

    pub fn with_hold(inner: R, activity: Activity, timeout: Duration, hold: Option<Hold>) -> Self {
        let deadline = activity.last() + timeout;
        Self {
            inner,
            activity,
            timeout,
            hold,
            sleep: Box::pin(tokio::time::sleep_until(deadline)),
        }
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for IdleRead<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = &mut *self;
        let before = buf.filled().len();
        if let Poll::Ready(result) = Pin::new(&mut this.inner).poll_read(cx, buf) {
            if buf.filled().len() > before {
                this.activity.touch();
            }
            return Poll::Ready(result);
        }
        if this.timeout.is_zero() {
            return Poll::Pending;
        }
        // The write half may have moved the deadline since the timer was set,
        // so an expired timer is a cue to look again rather than a verdict.
        loop {
            let deadline = this.activity.last() + this.timeout;
            if Instant::now() >= deadline {
                if this.hold.as_ref().is_some_and(|hold| hold()) {
                    this.activity.touch();
                    continue;
                }
                return Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "idle for too long",
                )));
            }
            if this.sleep.deadline() != deadline {
                this.sleep.as_mut().reset(deadline);
            }
            if this.sleep.as_mut().poll(cx).is_pending() {
                return Poll::Pending;
            }
        }
    }
}

/// A write half that counts as activity for its [`IdleRead`].
pub struct ActiveWrite<W> {
    inner: W,
    activity: Activity,
}

impl<W> ActiveWrite<W> {
    pub fn new(inner: W, activity: Activity) -> Self {
        Self { inner, activity }
    }
}

impl<W: AsyncWrite + Unpin> AsyncWrite for ActiveWrite<W> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = &mut *self;
        let result = Pin::new(&mut this.inner).poll_write(cx, buf);
        if matches!(result, Poll::Ready(Ok(n)) if n > 0) {
            this.activity.touch();
        }
        result
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// Split `sock` into halves that time out together after `idle` of silence.
pub fn idle_split(
    sock: TcpStream,
    idle: Duration,
    hold: Option<Hold>,
) -> (
    IdleRead<tokio::net::tcp::OwnedReadHalf>,
    ActiveWrite<tokio::net::tcp::OwnedWriteHalf>,
) {
    let (rd, wr) = sock.into_split();
    let activity = Activity::new();
    (
        IdleRead::with_hold(rd, activity.clone(), idle, hold),
        ActiveWrite::new(wr, activity),
    )
}

/// Out of descriptors, buffers or memory: errors that clear only when
/// something else lets go, so retrying at once cannot help.
fn is_exhaustion(e: &io::Error) -> bool {
    // EMFILE, ENFILE, ENOBUFS and ENOMEM on Linux. Other platforms get the
    // shorter backoff, which is still bounded.
    matches!(e.raw_os_error(), Some(24 | 23 | 105 | 12)) || e.kind() == io::ErrorKind::OutOfMemory
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The loop that ended on the first error now outlives any number of them.
    #[tokio::test]
    async fn accept_keeps_going_past_errors() {
        let mut errors = vec![
            io::Error::from_raw_os_error(24),
            io::Error::from(io::ErrorKind::ConnectionAborted),
            io::Error::from_raw_os_error(24),
        ];
        let accepted = tokio::time::timeout(
            Duration::from_secs(5),
            accept_with(
                || {
                    let next = errors.pop();
                    async move {
                        match next {
                            Some(e) => Err(e),
                            None => Ok("the connection"),
                        }
                    }
                },
                "test",
            ),
        )
        .await
        .expect("accept returns once the errors stop");
        assert_eq!(accepted, "the connection");
    }

    /// Silence in both directions ends the read; a write keeps it alive.
    #[tokio::test]
    async fn a_quiet_connection_times_out_and_a_busy_one_does_not() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (near, mut far) = tokio::io::duplex(64);
        let (rd, wr) = tokio::io::split(near);
        let activity = Activity::new();
        let mut rd = IdleRead::new(rd, activity.clone(), Duration::from_millis(200));
        let mut wr = ActiveWrite::new(wr, activity);
        let mut buf = [0u8; 8];

        // Writing every 100 ms keeps a 200 ms timeout from firing.
        let started = std::time::Instant::now();
        let reading = tokio::spawn(async move {
            let r = rd.read(&mut buf).await;
            (r.map_err(|e| e.kind()), started.elapsed())
        });
        for _ in 0..5 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            wr.write_all(b"x").await.unwrap();
            far.read_exact(&mut [0u8; 1]).await.unwrap();
        }
        let (result, took) = reading.await.unwrap();
        assert_eq!(result, Err(io::ErrorKind::TimedOut));
        assert!(
            took >= Duration::from_millis(650),
            "timed out while busy, after {took:?}"
        );
    }

    #[tokio::test]
    async fn a_zero_timeout_never_fires() {
        use tokio::io::AsyncReadExt;
        let (near, _far) = tokio::io::duplex(64);
        let mut rd = IdleRead::new(near, Activity::new(), Duration::ZERO);
        let mut buf = [0u8; 8];
        assert!(
            tokio::time::timeout(Duration::from_millis(200), rd.read(&mut buf))
                .await
                .is_err()
        );
    }

    /// A connection the hold keeps quiet is not timed out; once the hold
    /// lets go, the limit runs from there and fires.
    #[tokio::test]
    async fn a_held_connection_is_not_timed_out_until_released() {
        use std::sync::atomic::AtomicBool;
        use tokio::io::AsyncReadExt;
        let (near, _far) = tokio::io::duplex(64);
        let held = Arc::new(AtomicBool::new(true));
        let flag = held.clone();
        let hold: Hold = Arc::new(move || flag.load(Ordering::Relaxed));
        let mut rd = IdleRead::with_hold(
            near,
            Activity::new(),
            Duration::from_millis(100),
            Some(hold),
        );
        let mut buf = [0u8; 8];
        assert!(
            tokio::time::timeout(Duration::from_millis(450), rd.read(&mut buf))
                .await
                .is_err(),
            "timed out while held"
        );
        held.store(false, Ordering::Relaxed);
        let err = tokio::time::timeout(Duration::from_millis(600), rd.read(&mut buf))
            .await
            .expect("fires after release")
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn running_out_of_descriptors_is_exhaustion() {
        assert!(is_exhaustion(&io::Error::from_raw_os_error(24)));
        assert!(!is_exhaustion(&io::Error::from(
            io::ErrorKind::ConnectionAborted
        )));
    }
}
