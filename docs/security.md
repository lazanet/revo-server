# Security posture: the account panel, the wire parsers, and what an operator can still do

This is the operator-facing counterpart to the per-title `STATUS.md` entries:
not "is a title's wire layout verified" but "what happens when the thing
talking to this server is hostile rather than a real client or a mistaken
one." Four topics, each closed or documented to the point a deployment
decision can be made about it: TLS for the account panel, registration
hardening, fuzzing of the binary parsers, and the PES6-era login token's
replayability.

## 1. TLS in front of the account panel

The account panel (`crates/pes-server/src/web.rs`) speaks plain HTTP only -
see `WebConfig::port`'s doc in `crates/pes-server/src/config.rs` for the
reasoning, the same one that keeps this project's game services off TLS by
default (`docs/setup.md`, `tools/tls-front/`). `deploy/Caddyfile` and
`deploy/nginx.conf` are working reverse-proxy examples that terminate TLS in
front of it, with HSTS, and `deploy/README.md` walks through wiring one up
end to end, including why a reverse proxy was chosen over a native `rustls`
listener (**chosen**: certificate provisioning and renewal is the actual hard
part of "serve TLS", and a reverse proxy already solves it for free or with
tooling every operator already has).

**Trusted-proxy `X-Forwarded-For`.** Behind a reverse proxy, every request's
TCP peer is the proxy itself, which would otherwise make every visitor share
one rate limit. `WebConfig::trusted_proxies` (a list of proxy addresses this
deployment runs) and `web_security::effective_peer`
(`crates/pes-server/src/web_security.rs`) together let the panel read the
real client address from `X-Forwarded-For` - but **only** for a connection
whose own TCP peer is already on that list, never from the header's presence
alone. An empty `trusted_proxies` (the default) ignores the header entirely
and rate-limits by TCP peer, which fails safe. See
`web_security::tests` and
`web::tests::an_unconfigured_deployment_ignores_a_self_reported_forwarded_address`
for this checked directly - a client cannot claim its own forwarded address to
reset a rate limit or evade a ban.

## 2. Registration hardening

All of the following is off unless a deployment configures it; a fresh
`revoserver.toml` behaves exactly as before.

**Per-IP and global registration limits** already existed
(`WebLimits::register`, `AccountCreation` in `pes_service_gate::limit`) before
this work and are unaffected by it; see
`web::tests::registration_is_capped_per_address_and_globally`.

**Captcha or self-hosted proof of work** (`crate::captcha`, configured under
`[captcha]` in `crate::config::CaptchaConfig`). Three providers:

- `"hcaptcha"` / `"turnstile"` verify a browser-solved challenge with a
  server-to-server POST to the provider's own `siteverify` endpoint
  (`captcha::verify_remote`), using `ureq` - the same dependency already used
  for the Steam profile fetch in `steam_verify.rs`. This network call only
  happens when one of these providers is configured; `"none"` (the default)
  never makes it.
- `"pow"` is self-hosted and needs no third party: the registration form
  embeds a signed, expiring challenge and a small inline script that uses the
  browser's own `crypto.subtle.digest` to find a nonce whose SHA-256 has
  enough leading zero bits (`CaptchaConfig::pow_difficulty`, chosen at 18 by
  default). Nothing is stored server-side between issuing the challenge and
  checking it - the challenge signs its own expiry the same way
  `crate::tokens` signs a mailed link, just under a secret generated fresh
  per process rather than a configured one, since a PoW challenge only needs
  to survive a few minutes.
- An unrecognised provider name refuses registration outright rather than
  behaving like `"none"`, so a typo in the config file cannot silently turn
  the gate off.

**Email verification and password reset** (`[email]`,
`crate::config::EmailConfig`; `crate::mail` for sending; `crate::tokens` for
the signed links). Both routes exist only while `email.enabled` is true, and
both use the same signed-expiring-token shape: an HMAC-SHA256 over the
account id, an expiry, and a purpose string (`"verify-email"` or
`"reset-password"`), keyed by the required `email.token_secret`. A token
issued for one purpose cannot be replayed as the other, and neither
`token_secret` nor the SMTP credentials ever reach a browser - see
`tokens::tests` for the purpose-crossing and tamper cases, and
`web::tests::a_reset_token_cannot_be_replayed_as_a_verification_token`.

A password reset ends every other session logged in as that account
(`WebApp::drop_sessions_of`), the same way an admin ban does, and its
confirmation page says explicitly that the website password and the in-game
credential are different things - see section 3 below and
`web::tests::a_valid_reset_token_sets_a_new_password_and_signs_out_other_sessions`.
A password-reset request answers identically whether or not the address is on
file (`WebApp::do_forgot_password`), which is the entire point: the response
must never be usable to enumerate which emails are registered -
`web::tests::forgot_password_answers_the_same_whether_or_not_the_address_exists`
checks this directly, and the endpoint has its own rate limiter
(`WebLimits::forgot_password`) since every request costs an email send even
when the address does not exist.

`crate::mail` is a minimal hand-written SMTP client (RFC 5321's `EHLO`/`MAIL
FROM`/`RCPT TO`/`DATA`, optional `AUTH PLAIN`), not `lettre` - see its module
doc for why, and for what it deliberately does not do: no STARTTLS, so point
`smtp_host` at a local relay (Postfix, msmtp, or a cloud provider's relay
agent) that already does the outbound TLS hop, the same architecture behind
most self-hosted mail sending regardless of what originates the message. A
mail send failing (an unreachable host, a rejected recipient) never fails the
request that triggered it - registration, an email change, a reset request -
only leaves the mail unsent, logged at `warn`; see
`web::tests::an_email_send_failure_does_not_fail_the_request_that_asked_for_it`.

## 3. The PES6-era login token is replayable by design

Read `docs/community-services.md` sections 1 and 1b before this. The short
version: PES5/PES6/WE2007's `0x3003` login carries a Blowfish-ECB ciphertext
whose plaintext is a fixed function of the CD key and the game password
(`pes_identity::pes6_login_digest`). This server authenticates by comparing that ciphertext
against a stored value - a **bearer token**, not a password proof. Whoever
holds the sixteen bytes at the credential range of a captured `0x3003` can
present them from anywhere and this server has no way to tell that apart from the legitimate holder
logging in again. This is a fact about the protocol Konami shipped, not a bug
in this project; nothing server-side can turn a bearer credential into a
proof of possession after the fact.

What an operator can actually do about it, in decreasing order of how much
this project already implements:

- **Short-lived, regenerable game passwords.** The account panel already
  generates a random game password per account
  (`SqliteIdentity::ensure_game_password`) rather than deriving it from the
  website password, and `/account/game-password/regenerate` lets a player
  invalidate a leaked one and get a fresh digest on demand
  (`WebApp::regenerate_game_password`). This is the cheapest real mitigation
  available today: a captured token stops working the moment the player
  regenerates, and nothing else about their account has to change.
- **One login per account** (`[access] one_login_per_account`, already
  implemented before this work - `access::AccessPolicy::refuse_duplicate_login`).
  Refuses a second login of an account already online
  (`access::LOGIN_ALREADY_ONLINE`), which does not stop a stolen token being
  *used*, but stops it being used *concurrently* with the legitimate player,
  which is often how theft is first noticed.
- **Per-account IP pinning** (`[access] pin_login_ip`,
  `access::AccessPolicy::check_login_ip`, added by this work). An account is
  pinned to the first address it is seen logging in from for as long as this
  process runs; a login from any other address is refused the same way a
  wrong credential is (`login::LOGIN_REFUSED` - reusing the existing refusal
  code rather than minting a new, unverified one the client has never been
  sent). **Chosen**, and worth stating plainly what it does not cover: the
  pin lives in memory only and resets on every restart, and a player whose
  own address changes (a new mobile-carrier session, a home router
  reconnecting) is locked out until the process restarts or an operator
  clears it from `/admin/ipbans` (`AccessPolicy::unpin`, `docs/admin.md`'s
  "Runtime IP bans"; kept in memory rather than persisted, for the same
  reason the pin itself is - see that section). It is a real mitigation
  against a token captured on one network being replayed from a different one
  while this process keeps running, and nothing stronger than that. See
  `access::tests::ip_pinning_locks_an_account_to_its_first_address` and the
  tests around it, including `unpinning_lets_the_next_address_pin_the_account_again`.

None of this changes what the wire protocol is. An operator running a public
server with strangers should assume a leaked game password is usable until
regenerated, and should turn on `pin_login_ip` and `one_login_per_account`
if the playerbase's addresses are stable enough that neither becomes a
nuisance (a small or invited community is the good case for both; a large
public one on residential ISPs with dynamic IPs is the bad case for
`pin_login_ip` specifically).

## 4. Fuzzing the binary parsers

`fuzz/` (see its own `README.md`) is a `cargo-fuzz` workspace, deliberately
**not** a member of the root workspace so an ordinary `cargo build`/`cargo
test` never needs a nightly toolchain or pays for a sanitizer-instrumented
rebuild. Seven targets, one per untrusted-input decoder that had never been
exercised this way before:

| Target | What it fuzzes |
|---|---|
| `fixedbinary_frame_decode` | `pes_proto::codec::decode_with` - the XOR/MD5 frame header and body |
| `fixedbinary_packet_parse` | `TitleProfile::parse`/`handle_directly` on PES6's and PES5's profiles, given an arbitrary packet |
| `fixedbinary_reassembly` | `pes_proto::codec::Decoder`, fed a few bytes at a time like a real socket |
| `login_decrypt` | `pes_proto::LoginCipher` (Blowfish-ECB) under both the PES6 and PES 2013 keys |
| `kv_envelope_text` | `pes_era_keyvalue::envelope::try_decode_body` - the 2010-2013 generation's encrypted `key=value` frame |
| `kv_envelope_messagepack` | `pes_proto::kv2021::decode` - the 2021 generation's MessagePack inner body, including its optional deflate |
| `kv_chunk_reassembly` | `pes_era_keyvalue::envelope::chunk_slice` - reassembling a message split across frames, the function whose own doc names a real overread bug this class of input already produced once |

Each target ran for a short session against libFuzzer with no crash found
(see the commit that added them for the exact run). Running them again, and
for longer, is `cargo +nightly fuzz run <target> -- -max_total_time=<secs>`
from inside `fuzz/`; a crash is written under `fuzz/artifacts/<target>/` and
should become a permanent regression test in the relevant crate's own suite,
not a fixture kept only in `fuzz/` - see the README for why.

Complementing the fuzz targets, `crates/pes-proto/tests/roundtrip_fuzz.rs`
and `crates/pes-era-keyvalue/tests/envelope_roundtrip_fuzz.rs` are bounded,
deterministic, proptest-style checks over the same decoders that run in
plain `cargo test --workspace` - no nightly toolchain, no separate
invocation, and a fixed seed so a failure reproduces without a saved corpus.
They check properties (encode-then-decode recovers the original; a streaming
decoder is indifferent to how its input is chopped up) as well as "never
panics", which a fuzz target alone would only tell you about after the fact.

## 5. Account notifications: SMTP TLS, and why the in-game channel never carries a credential

`crates/pes-server/src/mail.rs` speaks SMTP over plain TCP, `STARTTLS`
(`EHLO`, `STARTTLS`, a TLS handshake, then a second `EHLO`) or implicit TLS
before any SMTP byte, chosen per deployment with `[email] tls =
"none" | "starttls" | "tls"`. Both TLS modes use `rustls` with the
`webpki-roots` root store - the same one `ureq`'s `tls` feature already pulls
in elsewhere in this crate - and verify the relay's certificate against it;
there is no `skip-verify` option for this client, unlike `tools/dnshook`'s,
because this client's whole job is reaching a mail relay an operator typed
in, not a game server this project runs itself. **Chosen default: `none`**,
for backward compatibility - every deployment configured before this existed
pointed `smtp_host` at a local relay speaking plain SMTP, and defaulting to
`starttls` would silently start requiring a capability that relay may not
offer. A deployment pointing directly at a remote relay (`smtp.gmail.com:587`,
for instance) sets `tls = "starttls"` explicitly.

`crates/pes-server/src/notify.rs` is what the web panel actually calls for
an email-verification link or a password-reset link, instead of `mail.rs`
directly. It tries a list of channels in order (`[notify] channels`, see
`Config::notify_channels` for the exact default) until one delivers:

- **`email`** - `mail.rs`, above.
- **`game`** - a server-originated chat line to every live connection of the
  account, via a new `Command::AdminNotifyAccount` reaching the World the same
  way an admin's mute or kick already does.
- **`webhook`** - one JSON `POST` to an operator-configured URL (a Discord,
  Matrix or Telegram bridge, typically). Off unless `[notify] webhook_url` is
  set.

**The in-game channel never carries the credential itself, for either
purpose.** A password-reset link or code is a bearer credential - whoever
reads it can set that account's password - and game chat has no
confidentiality guarantee comparable to an email inbox: a spectator in the
same room, a shared screen, a stream. Email verification is judged the same
way and not merely for consistency: verifying an address means proving the
account controls *that address*, which is only established by something
arriving there, so handing the same proof out over an unrelated channel would
let an account "verify" an address it never received anything at. Both
purposes therefore mark the in-game channel `carries_credential() == false`
in `notify.rs`, and `NotifierChain::notify` never counts its delivery as
satisfying the notification - it only sends a courtesy line ("a verification
email was sent", "a password reset was requested, check your email") to a
player who happens to be online, and the chain still moves on to a channel
that can actually deliver the credential. A deployment with neither `email`
nor `webhook` configured therefore cannot deliver a password reset at all,
and `WebApp::do_forgot_password` says so on the page rather than claiming one
was sent - see that function's doc for why this is one of the few cases in
the panel where the response is allowed to differ by server configuration
rather than being identical for every visitor (the difference reveals nothing
about which addresses are registered, only that this server has no delivery
channel configured at all).

## 6. Hardening for a public deployment

- A panic while the World applies one command is caught, logged and that command's result dropped, so one malformed packet cannot end the server for every player.
- Header names and values lose CR and LF when a response is serialized, so request-derived text cannot split a response.
- Panel pages send `X-Frame-Options: DENY`, `X-Content-Type-Options: nosniff` and `Referrer-Policy: same-origin`.
- The relay pairing service answers only datagrams that start with `PAIR1`, so it cannot be used to reflect error replies at a spoofed address.
- Raw request bodies are logged with debug escaping, so a body cannot forge log lines.
