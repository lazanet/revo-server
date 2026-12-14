//! Errors a client reports about itself, handed to the operator's log.
//!
//! A client says what went wrong in a handful of places the server already
//! parses: the log it uploads (`CMD_SEND_LOG`), the reason on an abnormal end
//! (`CMD_SEND_ABNORMALEND`) and the verdict of its relay check
//! (`CMD_SET_GAMERELAY_CHECK_RES`). Each is logged here as one `warn` event
//! on the [`TARGET`] target, with fixed fields, so the server binary can keep
//! them in a ring for its admin page without this crate depending on it. The
//! connection and profile are the only identity the era code has; the binary
//! resolves them to a player and a title.

use pes_proto::kv::KvMessage;

/// The tracing target every report is logged on.
pub const TARGET: &str = "client_error";

/// Log one client-reported error. `conn` and `profile` are zero where the
/// caller does not know them.
pub fn report(source: &str, code: &str, conn: u64, profile: i64, detail: &str) {
    tracing::warn!(
        target: "client_error",
        source,
        code,
        conn,
        profile,
        detail,
        "client error"
    );
}

/// Log the error a request reports, if it reports one. Called with the
/// connection the request came in on.
///
/// - `CMD_SEND_ABNORMALEND` with a `reason` other than `GIVEUP` or `EXIT`
///   (those two are a player quitting, not a fault); the reason is the code
///   (observed values include `NO_OPERATION` and `SYNC_FAILED`), and the
///   client's own `error_code` is the detail (OBSERVED: `NO_OPERATION`, the
///   game calling a match off for want of input, came with
///   `VIXT2255_0x1a000000`).
/// - `CMD_SET_GAMERELAY_CHECK_RES` whose `error_code` is not `NOERR`, with
///   `failed_reason` as the detail (observed field names).
pub fn note_request(conn: u64, request: &KvMessage) {
    match request.command() {
        Some("CMD_SEND_ABNORMALEND") => {
            let reason = request.text("reason").unwrap_or("UNKNOWN");
            if !matches!(reason, "GIVEUP" | "EXIT") {
                let detail = request.text("error_code").unwrap_or_default();
                report("CMD_SEND_ABNORMALEND", reason, conn, 0, detail);
            }
        }
        Some("CMD_SET_GAMERELAY_CHECK_RES") => {
            let code = request.text("error_code").unwrap_or("UNKNOWN");
            if code != "NOERR" {
                let detail = request.text("failed_reason").unwrap_or_default();
                report("CMD_SET_GAMERELAY_CHECK_RES", code, conn, 0, detail);
            }
        }
        _ => {}
    }
}
