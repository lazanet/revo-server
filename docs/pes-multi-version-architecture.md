# Supporting the whole PES line

What is publicly available for the modern titles, what it implies about protocol
continuity across the family, and how to structure the server so later titles are
additive rather than a rewrite.

This is the design note written before the later titles were brought up. Every
title from PES4 to PES 2021 is now served (README, `docs/titles.md`); sections 2
and 3 record what was believed at the start and are superseded by
`docs/pes2021-gate-sequence.md` and the per-title bring-up documents.

---

## 1. Landscape

PES5, PES6, WE9 and WE2007 are the mature fixed-binary titles. PES 2021 was the
hardest target at the time of writing, because its weight sits in a persistent web economy (section 2).

**A boundary worth stating.** Studying the game client's own protocol is what
this project does. Extracting or decompiling anyone else's server code is a
different thing and is not on the table. Everything below comes from the
game's behaviour and from public research.

## 2. What PES 2021 was first understood to do (superseded)

The client talks to `pes21-x64-gate.cs.konami.net`, `pes21-x64-stun.cs.konami.net`,
`ntl.service.konami.net` and `ntleu.service.konami.net`, across four distinct surfaces
where PES6 had one.

| Surface | Transport | Detail |
|---|---|---|
| ConnectGate | TCP 5739 | Konami's "NclMio" binary protocol, obfuscated with a cyclic 4-byte XOR |
| STUN | UDP | RFC 5389 with the standard magic cookie `0x2112A442` and XOR-MAPPED-ADDRESS |
| Web API | HTTPS, TLS 1.3 | JSON over REST. `/ntl/api/GateInfo.php` bootstraps; `/api/myclub/*` serves user data and squads |
| Identity | - | Steam auth tickets, validated against `ISteamUserAuth/AuthenticateUserTicket` |

Two consequences matter more than the details.

**Gameplay is still peer-to-peer.** A real STUN service with XOR-MAPPED-ADDRESS exists
to support direct client-to-client connections. Despite the gate host being described in
some write-ups as a relay, the presence of STUN means the server is still doing
rendezvous rather than carrying match traffic. The favourable resource model from the
PES6 analysis survives into the modern titles.

**The weight moved to the web API.** The weight is not the realtime path but MyClub is a persistent game economy: squads, inventory, player
items, transfers, stats, all served as JSON from a real database. PES6's entire
persistent surface was seven small tables. This inverts where the engineering cost sits.

## 3. The continuity finding

The public PES 2021 research describes a packet header built as big-endian
`u16 command`, `u16 length`, `u32 sequence`, followed by the body, with the whole packet
XORed by a repeating 4-byte key.

Compare with the PES6 header verified in phase 0: big-endian `u16 id`, `u16 length`,
`u32 count`, a 16-byte MD5, then the body, with the whole packet XORed by a repeating
4-byte key.

Same header shape. Same obfuscation scheme. Different key. Fifteen years apart. The only
structural difference is that the modern framing appears to drop the digest.

**Confidence.** The PES6 half is verified: phase 0 implements it and round-trips it.
The NclMio half is not. It comes from a research repository whose protocol module is
sixteen lines long, and that repository contains a visible misunderstanding: it derives
a command ID as `payload_length ^ 0x2E64`, but `0x2E64` is simply bytes 2 and 3 of its
own XOR key. That "formula" is the obfuscation being applied to the length field,
mislabelled as a derivation. A repository that has conflated its own cipher with a
protocol rule has not finished understanding the protocol.

So: treat the shared header shape as a **promising hypothesis to test against a
capture**, not as an established fact. It is strong enough to shape the architecture,
because the cost of being wrong is one configuration struct.

## 4. The architecture

Four layers, distinguished by how much each can be reused across titles. Getting this
distinction right is the whole answer.

| Layer | Contents | Reusable across titles |
|---|---|---|
| **L1 Transport and framing** | Listeners, byte framing, obfuscation | Partly. The binary framing looks like one family, but the service topology differs completely |
| **L2 Session and identity** | Authentication, account resolution | The port is reusable; every implementation is era-specific |
| **L3 Domain model** | Users, lobbies, rooms, matches, presence, chat, results | **Yes. This is the actual asset.** |
| **L4 Body serialization** | Field layouts, JSON schemas | No. Per-title, always |

A lobby is a lobby in 2006 and in 2021. Two players agree to a match, exchange
addresses, play, and a result is recorded. That domain model is worth building once and
is why supporting many titles is tractable at all. Everything above and below it is
per-title work that no amount of design avoids.

Five requirements follow.

### 4.1 Heterogeneous services, not a list of TCP ports

This is the largest gap in the current plan, which assumes every listener is a TCP
socket speaking one binary protocol. PES 2021 needs TCP, UDP and HTTPS simultaneously.

```rust
pub enum Service {
    /// Length-framed binary over TCP. PES5/6 services, NclMio ConnectGate.
    TcpBinary { port: u16, framing: Framing, handlers: HandlerTable },
    /// Datagram service. STUN, and any future UDP surface.
    Udp { port: u16, handler: DatagramHandler },
    /// REST surface. MyClub, GateInfo, registration.
    Http { port: u16, tls: Option<TlsConfig>, routes: Router },
}
```

A title profile is then a list of services rather than a list of ports. Cheap to
introduce now, invasive later once listeners are hardcoded.

### 4.2 Framing as configuration

**Implemented today.** `Framing` carries the obfuscation key and whether a digest is
present; `Framing::PES6` and `Framing::NCLMIO` are presets. The codec is parametrized
over it, and the test suite exercises both, including that the two are not silently
interchangeable and that the attacker-controlled length field is bounded under each.

The NclMio preset is explicitly marked unverified in its documentation. It exists to
prove the codec is genuinely general, not to claim knowledge we do not have.

### 4.3 The World stays free of wire concepts

No packet identifiers, no byte offsets, no `Framing`, no JSON in the domain layer. It
deals in accounts, lobbies, rooms, matches and results. This is the discipline that
makes L3 reusable, and it is easy to violate one convenience field at a time.

It also happens to be what makes the World testable at memory speed and deterministically
replayable, so the constraint pays for itself immediately rather than only when a second
title arrives.

### 4.4 Per-title profile crates

Each title owns its service topology, framing configuration, handler tables and body
codecs, and depends on the shared domain model rather than the reverse:

```
pes-proto      Framing, codec, obfuscation. Title-agnostic.
pes-world      Domain model. No wire concepts.
pes-storage    Storage trait, events, WAL, projector.
pes-identity   IdentityProvider port.
pes-title-pes6     Framing::PES6, five TCP services, PES6 handler tables and layouts.
pes-title-pes5     Framing::PES6, PES5 service set and handler tables.
pes-title-pes21    Framing::NCLMIO, ConnectGate + STUN + HTTPS, Steam identity.
pes-server     Composes a profile and runs it.
```

Adding a title is a new crate, not a change to existing ones.

### 4.5 Identity and rendezvous are already the right shape

Two earlier decisions turn out to generalize, which is mild evidence the seams are in
sensible places.

**`IdentityProvider`**, introduced for the SMF question, covers this cleanly. PES6
resolves a bearer token; PES 2021 validates a Steam ticket; SMF resolves a forum
account. Same port, three implementations.

**Rendezvous** should be one component with two frontends. Both eras solve the same
problem, exchanging peer addresses so clients can connect directly. PES6 does it inside
the lobby protocol using client-reported addresses; PES 2021 uses real STUN. The
underlying "who is in this room and what are their addresses" state is identical.

## Can one server serve several titles at once?

Yes, and most of what it needs is already in place. The question came up after the
framing work, and the packet layouts answer it clearly.

### Why it works

**Ports are the discriminator.** Every game hardcodes its own service ports, and
they do not collide:

| Title | Ports |
|---|---|
| PES5 / PES6 / WE2007 | 10881, 20200, 20201, 20202 (PES6 login), 20203 (WE2007 login) |
| PES 2010-2013 | 15010 |
| PES 2021 | 5739 TCP, 5730-5740 UDP, 80/443 HTTP |

So a single process binds every port and attaches the right title profile to each
listener. No protocol sniffing, no ambiguity, no negotiation. Within the PES5/PES6
family, where several ports are shared, the login port distinguishes PES6 from
WE2007, which is what `Variant::from_login_port` already does.

**The layers below and above the title are shared.** The codec differs only by an
obfuscation key and a digest choice, both already configuration. The domain model
holds no wire concepts, so lobbies, rooms, matches and presence are the same code
whatever is speaking. What remains per-title is the handler table and the body
layouts, which is exactly the `TitleProfile` surface.

**One account can hold several credentials.** The identity schema binds many
credentials to one account, so the same person authenticating from PES6 with a
bearer token and from a Steam title with a SteamID is one player with one set of
statistics. Without that, a polyglot server would be several servers sharing a
process.

### The one thing that must be true

**Lobbies have to be title-scoped.** Players of different titles cannot play each
other: different binaries, different netcode, no interoperability. A PES6 player
must therefore never see a PES 2013 room, because joining it could only fail.

The same problem exists within a single family; comparing game version and
name before pairing two players solves it there. Our `World` does not
scope lobbies by title yet. That is a real gap, and it is the one piece of
polyglot support that is not already implicit in the design.

The fix is small and belongs in the domain layer rather than the protocol layer:
carry a title on the lobby configuration, and filter the lobby list and matchmaking
by the connection's title. Worth doing when the second title arrives, not before.

### What is not shared

Per-title work stays per-title, and no architecture removes it:

- Body layouts, which is the bulk of the effort for any new title.
- Authentication scheme, though the identity split already absorbs this.
- Service topology. PES 2021 needs TCP, UDP and HTTPS simultaneously, where the
  older titles need only TCP. That remains the largest structural gap for
  supporting it.
