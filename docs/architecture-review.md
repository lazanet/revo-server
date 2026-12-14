# Architecture review: eras, abstractions, the World, and a refactoring plan

Point-in-time review (2026-11-02); its findings are still open.

A point-in-time review of `pes-world`, `pes-runtime`, `pes-era-fixedbinary`,
`pes-era-keyvalue` and the composition root in `pes-server`, answering four
questions asked directly: does the era split still hold, what should be data
versus code, is the World modelled correctly, and what to do about it in what
order. Every claim below is marked **(observed)** when it comes from reading
the code cited next to it, or **(opinion)** when it is a judgment about what
that observation implies. File and line references are to this repository at
the commit this review was written against.

---

## 1. Does the era separation still hold?

**Yes, at the boundary that matters, and the boundary is drawn in the right
place.** `pes_proto::title::Era` (`crates/pes-proto/src/title.rs:44-57`)
splits on the one axis the family's own binaries differ on: whether the
packet id names the command with a fixed-offset body (`FixedBinary`, PES5
through WE2007) or names only a transport envelope whose `key=value` payload
carries the command in its own `msg` field (`KeyValue`, PES 2010 onward,
provisionally including PES 2017 and 2021). **(observed)** That split
produces two crates, `pes-era-fixedbinary` and `pes-era-keyvalue`, with no
code shared between them except through `pes-world` and `pes-runtime`, and
the World itself carries no wire concepts (verified below, section 3). That
is the design `docs/pes-multi-version-architecture.md` and
`docs/titles.md` called for, and it has held for five titles in
one crate and four (soon five, with 2017) in the other. **(opinion)**

Where it leaks is not at the era boundary. It is one level down, inside
`pes-era-keyvalue`, between **the two generations the KeyValue era actually
contains**: PES 2010-2013 (Blowfish, plain-text `key=value` bodies, one
service per TCP port) and PES 2017/2021 (the same envelope shape, but
MessagePack bodies over a single multiplexed port, `svrtype`-tagged). The
crate's own `Context` type documents this split explicitly
(`crates/pes-era-keyvalue/src/context.rs:1-29`): a 2010-era client visits
five separate destinations in sequence (`GATE → ACCOUNT → LOBBY/MENU`,
reconnecting each time), while a 2021-era client dials one port and tags
every request with which context it means
(`crates/pes-era-keyvalue/src/pes2021.rs:1-12`). **(observed)**

### Where the leak actually shows up

1. **Title-switches inside otherwise-shared handler modules.** `account.rs`,
   `menu.rs`, `gate.rs` and `envelope.rs` are meant to serve every KeyValue
   title, but each carries `if title == Title::Pes2013 { ... }` or
   `matches!(title, Title::Pes2021 | Title::Pes2017)` branches to change
   behaviour for one generation:
   - `crates/pes-era-keyvalue/src/account.rs:511` (`bridge.with_match_records()`
     only for PES 2013), `:587` (`player_data_as_record: title == Pes2017`)
   - `crates/pes-era-keyvalue/src/menu.rs:547,552,636` (PES 2013-only bridge
     wiring, team-id defaults, community handler)
   - `crates/pes-era-keyvalue/src/gate.rs:397` (`matches!(title, Pes2021 | Pes2017)`
     changes what the gate advertises)
   - `crates/pes-era-keyvalue/src/envelope.rs:370` (`BodyFormat::of` - text vs
     MessagePack, chosen by title)
   - `crates/pes-server/src/main.rs:222,362-364,736,853,863-865,1016` (several
     more of the same shape, in the composition root)

   **(observed)** None of these are large or hard to read individually. The
   pattern is what matters: the crate already has a clean, principled way to
   express "this title's client needs something different" -
   `pes_proto::title::TitleSpec`, a plain data struct with fields like
   `has_rating`, `max_per_side`, `publishes_team_selection`
   (`crates/pes-proto/src/title.rs:174-225`) - and these branches do not use
   it. They reinvent the same fact (`this is PES 2013`, `this is the 2021
   generation`) as a local boolean, in five different files, instead of
   reading it off `title.spec()` once. **(opinion)** `engine_generation` in
   `crates/pes-server/src/main.rs:358-365` is the clearest single example: a
   per-title fact (`WinningEleven/12.0` vs `/16.0`) that is exactly the shape
   of data `TitleSpec` already holds several of, expressed instead as a
   private `match` far from the type it is a fact about.

2. **PES 2013 and PES 2021 handlers have visibly diverged**, not because the
   era split is wrong but because nobody has gone back to unify what has
   grown up independently. `pes2013_match.rs` and `pes2021_world.rs` both
   parse match reports from the wire, and `pes2021_world.rs` says so in its
   own comment: `"The same reports PES 2013 sends, with the same fields... so
   the World keeps the same score"` and calls straight into
   `crate::pes2013_match::reports` / `::report` / `::teams`
   (`crates/pes-era-keyvalue/src/pes2021_world.rs:210-226`). **(observed)**
   That is the *good* outcome of two generations sharing a command shape: one
   generation's module is reused by the other's handler rather than
   duplicated. But it is reached by one generation's file reaching into the
   other's by name (`crate::pes2013_match::...` inside a file called
   `pes2021_world.rs`), which is a sign the shared part (match reporting)
   deserves its own module independent of either title, the way `context.rs`
   already is independent of both. **(opinion, low priority - see section 4)**

3. **The schema/catalog fallback is 2017/2021-specific by necessity, not by
   accident, and that is fine, but it is a second fallback layer stacked on
   top of a first one that already covers the whole era.** `catalog.rs`
   answers any of the 160 commands a PES 2010-era decompile enumerated, for
   every KeyValue title
   (`crates/pes-era-keyvalue/src/catalog.rs:1-35`). **(observed)** `schema.rs`
   exists only because PES 2017 and 2021 ship a *different* command
   vocabulary that a 2010-era catalog does not cover, read directly out of
   each binary's own generated encoders/decoders
   (`crates/pes-era-keyvalue/src/schema.rs:1-21`). **(observed)** Both are
   wired into the handler chain as the last two links, in that order,
   everywhere a 2017/2021 profile is built
   (`crates/pes-era-keyvalue/src/pes2021.rs:47-49`). This is not era
   separation leaking - it is exactly what `TitleSpec`/`ContextHandler` are
   for: a per-generation fact (which command vocabulary exists) expressed as
   an extra handler rather than a branch. The only real cost is that a
   coverage report now has to read two fallback layers to know whether a
   command is "answered by someone who understood it" or "answered by a rule
   that has never seen it," and `Fidelity::Unmapped` vs `Fidelity::Partial`
   already makes exactly that distinction
   (`crates/pes-era-keyvalue/src/service.rs:62-86`). **(opinion: no action
   needed here.)**

### Should 2017/2021 be their own era/crate?

**No - not as a top-level `Era`, and moving them to a separate crate right
now would cost more than it returns.** Three reasons, all from what is
actually observed:

- The wire envelope, the `msg`-named command, the `Context`/`svrtype`
  concept, `ContextHandler`, `Chain`, `catalog.rs`'s blanket fallback, and
  most of `menu.rs`/`account.rs`/`room.rs` genuinely are shared between PES
  2013 and PES 2021 - not superficially, but at the level of the actual
  handler code being called (point 2 above). Splitting the crate now would
  either duplicate all of that or leave the new crate depending on the old
  one for most of what it does, which is a crate split in name only.
- `Era::KeyValue` is defined by body encoding (`key=value` vs MessagePack
  bytes), which the doc comment on `Era` is explicit is "the one axis on
  which the two generations genuinely differ"
  (`crates/pes-proto/src/title.rs:39-42`). MessagePack-vs-text is a
  **codec** difference (`BodyFormat`, already a title-driven parameter,
  `envelope.rs:366-372`), not a difference in what a command *is*. Adding a
  third `Era` variant for "KeyValue but MessagePack" would fork the
  `ContextHandler`/`Chain`/`Context` machinery for no protocol reason, since
  none of that machinery cares which body encoding it is wrapping.
- Support levels say this isn't mature enough to be worth partitioning yet:
  PES 2017 and 2021 were `Support::Implemented` when this was written and
  are `Verified` since 2026-10-27 (retail clients accepted their traffic in
  every applicable column); the argument stands that the shared shape has not
  settled. Carving out a crate boundary crystallises today's guess about what is
  shared; better to let the shape settle against more capture evidence first.

What *would* be worth doing, and is cheap: **a `pes2013_2021_match.rs` (or
similarly named) module for the match-report parsing both generations
share**, so `pes2021_world.rs` stops reaching into a file named after a
different title (item 2 above), and **routing the scattered `title ==`
checks (item 1) through `TitleSpec`** rather than local booleans. Neither
requires a crate split. See section 4 for sequencing.

---

## 2. New abstractions vs. per-title configuration

### What is genuinely data, and is already treated as such

`pes_proto::title::TitleSpec` is the right shape and mostly used correctly:
era, framing, service roles, the undiscoverable gate port, `max_per_side`,
`has_rating`, `publishes_team_selection`, and `support`, all as plain fields
on a `const fn spec(self) -> TitleSpec` match, with struct-update syntax so
a later title (`We9`, `We2007`) inherits everything from its generation's
first entry and overrides only what differs
(`crates/pes-proto/src/title.rs:277-455`). **(observed)** This is a genuine
success: `docs/titles.md` and the doc comment on the file both
call out that this is what stops "the eighth arm" problem - a difference
between titles that used to be a predicate re-checked at every call site is
now one field read once. The file's own test suite
(`title.rs:527-669`) enforces invariants about this table (no duplicate ids,
every title shares the 24-byte frame, gate port collisions are named and
frozen, capability differences are real) rather than trusting it by
inspection, which is the right level of paranoia for a table this central.

### What should be data and is not (yet)

The scattered `title == X` checks from section 1 are the clearest case:
`player_data_as_record`, `server_env_as_text`
(`crates/pes-era-keyvalue/src/pes2021.rs:129`), `handshake_login`
(`menu.rs:692`), `engine_generation` (`main.rs:358`) are all per-title facts
of exactly the kind `TitleSpec` exists to hold, expressed instead as ad hoc
matches or booleans passed around as constructor arguments. **(opinion)**
None of these are behaviour - none of them says *how* to do something
differently, only *whether* a title wants a variant of something the code
already knows how to do. That is the textbook definition of data that
escaped its table. Moving them into `TitleSpec` (or a KeyValue-era-specific
companion struct, since some of these - `server_env_as_text` - are meaningless
for the fixed-binary era and don't belong on the shared type) is mechanical
and safe to do incrementally, one field at a time, without changing any
handler's logic.

### What is genuinely behaviour, correctly left as code

The per-title record layouts (`profile_pes5.rs`, `replies.rs` in the
fixed-binary crate; every `pes2013_*.rs` / `pes2021_*.rs` module in the
keyvalue crate) are not candidates for a config table, and nothing in this
review suggests they should be. A record layout is not a fact about a title
that varies along a known axis; it is the actual specification of a wire
format, one title read out of one binary at a time, and turning it into
configuration would just be writing an interpreter for a table that is
harder to verify against a capture than code is. `docs/reverse-engineering-method.md`
and the corpus tests are built around exactly this understanding already.

### The handler chain: does `Chain<A, B>` scale?

**It works, and the design intent behind it - that the first handler to
claim a command wins, with a test (`Chain::overlap`) that fails if two
handlers claim the same command - is sound.**
(`crates/pes-era-keyvalue/src/service.rs:213-247`) But it does not scale in
the literal sense of the type it produces. The full PES 2021 profile type is:

```rust
pub type Pes2021Profile = ContextService<
    Chain<
        crate::pes2021_world::Pes2021World,
        Chain<
            Chain<crate::pes2021_clan::Pes2021Clans, crate::pes2021_social::Pes2021Social>,
            Chain<
                crate::pes2021_rooms::Pes2021Rooms,
                Chain<
                    GateHandler,
                    Chain<
                        AccountHandler,
                        Chain<
                            Pes2021MenuHandler,
                            Chain<
                                crate::pes2021_settings::Pes2021Settings,
                                Chain<MenuHandler, Chain<CatalogHandler, crate::schema::SchemaHandler>>,
                            >,
                        >,
                    >,
                >,
            >,
        >,
    >,
>;
```

(`crates/pes-era-keyvalue/src/pes2021.rs:34-57`, and its constructing
function `profile()` at lines 92-155 is ten levels of `Chain::new(...)`
nested by hand.) **(observed)** `menu.rs` builds a similarly deep chain for
the older generations independently (`menu.rs:493-509`). Three concrete
costs, all observed rather than hypothesised:

1. **Ordering is significant and invisible in the type.** The chain's
   comment at `pes2021.rs:27-33` explains *why* the World link goes first,
   clans before rooms, settings before the generic menu handler - but that
   reasoning lives in a comment next to a value, not in anything the
   compiler checks. Swapping two adjacent `Chain::new` arguments compiles
   silently and changes which handler answers an overlapping command; the
   only defence is `Chain::overlap()` being called in a test for every
   adjacent pair, which is easy to forget to add for a new link and does not
   fire for non-adjacent handlers three levels apart. **(opinion: this is the
   single largest risk in the KeyValue crate's structure. A silent ordering
   bug here reproduces exactly the "reply id copied from the wrong table"
   and "message no profile renders" failure classes the contributor guide already
   documents as the most expensive kind of bug this project has shipped.)**
2. **Adding the eleventh handler means editing a type alias, its
   constructor, and (if it is meant to compose with the type-erased
   `all_commands`/`settled` methods, which it already must) nothing else -
   but the type alias itself grows one level deeper every time**, and
   `rustc`'s error messages for a mismatched arm inside it are already long
   enough to be unpleasant (not measured here, but visible from the nesting
   depth alone).
3. **There is no way to inspect "the chain" as a collection** - no
   `for handler in chain.iter()`, no way to ask "which handlers exist" other
   than `all_commands()`/`settled()`, which `Chain` has to re-implement by
   hand at every level to flatten what a `Vec` would give for free
   (`service.rs:265-358`, one method per trait function, each recursing into
   both halves).

**Recommendation (concrete, see section 4 for priority):** replace
`Chain<A, B>` with `Vec<Box<dyn ContextHandler>>` (or a thin newtype around
one), built with a plain `vec![Box::new(h1), Box::new(h2), ...]` at each
title's `profile()` function. This is a `dyn` dispatch per command instead of
a static one, which costs a vtable indirection per handler tried - on a path
the codec docs already describe as "not on the hot path" for anything that
reaches the World (`crates/pes-server/src/durability.rs:6-8` uses the same
phrase for a different subsystem, and the same reasoning applies: command
dispatch happens once per client request, not once per frame byte). The
`Dispatcher` in `pes-runtime` already stores its per-connection profile as
`&(dyn TitleProfile + Send)` (`crates/pes-runtime/src/dispatch.rs:110`), so
this is not introducing dynamic dispatch to a crate that currently avoids
it - it is making the KeyValue crate's own internal composition consistent
with the dispatch style the runtime already committed to one layer up. The
ordering bug in point 1 becomes a runtime `Vec` a test can iterate and
assert `overlap()` pairwise over the whole list, not just adjacent pairs -
which is a strictly stronger check than what exists today, obtainable for
free from the refactor rather than needing separate work.

### Process-wide statics: a real and currently uncaught leak

A known weak point: these are called out by name
(`players()`/`matches()` in `pes2021_world.rs`), and reading them confirms
the concern and sharpens it. There are **four** independent
`OnceLock<Mutex<HashMap<ConnId, _>>>` process-wide globals in
`pes-era-keyvalue`, each invented separately to solve the same problem -
"I need state keyed by connection, and I am not the World, so I don't get to
own a field on it":

| Static | File | Keyed by | Cleaned up on disconnect? |
|---|---|---|---|
| `players()` | `pes2021_world.rs:56-59` | `ConnId → i64` (selected player) | **No** |
| `matches()` | `pes2021_world.rs:71-74` | `ConnId → (i64, bool)` (match id, is-owner) | **No** |
| `client_views()` | `bridge.rs:1584-1586` | `ConnId → ClientView` | **No** |
| `SHARED` | `pes2021_rooms.rs:171` | internal room-view state | **No** |

**(observed: no call to `.remove(&conn)` exists anywhere against any of
these four maps - verified by grepping the whole crate for `remove(&conn`
against each file, section 4's audit step reproduces this in under a
minute.)** Contrast this with how connection-scoped state is handled
everywhere state is *owned* by something that answers to `Command::Disconnected`:
`World::on_disconnected` (`crates/pes-world/src/world.rs:2256-2317`)
meticulously tears down every reference to a departing connection -
its session, its room seat, its quick-match reservation, its outstanding
friend and group requests - and `Dispatcher::remove`
(`crates/pes-runtime/src/dispatch.rs:131-134`) does the same for the
runtime's own per-connection maps (`conns`, `titles`, `parked`). **The
discipline exists in this codebase. These four statics sit outside it.**

**How bad is it, precisely?** `ConnId` is documented as generational - "a
reused slot never aliases a stale id" (`crates/pes-world/src/ids.rs:36-38`) -
meaning connection identifiers are never reused within a process's
lifetime. So this is **not** a correctness bug via aliasing (a leaked entry
for connection #4 will never be misread as belonging to connection #40004).
It is a **pure unbounded memory leak**, one entry per connection ever
accepted by that listener, for the life of the process. On a server that
restarts periodically this may never be noticed; on a long-running
deployment serving PES 2021 or PES 2013 traffic (the two titles that reach
these handlers) it grows without bound and is exactly the shape of bug
`pes-server/tests/startup.rs` exists to catch for *binding* failures but
nothing in the test suite currently exists to catch for *resource growth*
failures. **(opinion, and a gap: there is no test anywhere in the workspace's test suites
that connects a hundred clients, disconnects
them, and asserts these maps returned to empty.)**

**Recommendation:** a single shared abstraction in `pes-runtime`, something
like

```rust
pub struct ConnScratch<T>(Mutex<HashMap<ConnId, T>>);
impl<T> ConnScratch<T> {
    pub fn set(&self, conn: ConnId, value: T);
    pub fn get(&self, conn: ConnId) -> Option<T> where T: Clone;
    pub fn take(&self, conn: ConnId) -> Option<T>;
}
```

wired into `Dispatcher::remove` (or a registry of `ConnScratch`-like
handles the dispatcher sweeps on every `Command::Disconnected`) so that
*any* era crate needing "state keyed by connection that outlives one
request" gets cleanup for free instead of writing another `OnceLock` and
forgetting the other half. This does not need to happen before the four
existing leaks are fixed by hand - see section 4 - but building it at the
same time means the fifth instance of this pattern (there will be one) does
not reintroduce the bug.

---

## 3. Is the World modelled correctly?

### Title-specific concepts leaking into the domain

**Mostly clean, with one considered, deliberate, and correctly-scoped
exception.** `pes_proto::Title` itself appears inside `pes-world` in exactly
the places that decide which players may share state, and nowhere else:

- `Command::Connected` carries a `title: pes_proto::Title`
  (`crates/pes-world/src/command.rs:23`), because which game a connection
  speaks is fixed by which port accepted it, and the World has to know that
  to keep lobbies title-scoped.
- `World`'s internal `Session` and `LobbyConfig` carry a `title: Title` field
  each (`crates/pes-world/src/world.rs:110-116,132-133`), used exactly three
  ways: filtering the lobby list and quick-match candidate lobbies to the
  connection's own title (`world.rs:695-697,1667-1673,2455-2457`), and
  refusing a challenge across titles via `Title::can_share_lobby_with`
  (`world.rs:1847-1856`, backed by a dedicated test,
  `title.rs:661-668`, asserting this is `false` for every pair including a
  title and itself under a different variant).
- `TitleSpec::publishes_team_selection` is read once, to decide whether
  picking a team is broadcast immediately or only surfaces when the match
  starts (`world.rs:1108-1112`) - a real behavioural difference between the
  2005 and 2006 generations that the World has to act on, not a wire
  concept.

**(observed)** This is the *right* amount of title-awareness for a domain
model whose whole reason for existing is that a lobby is a lobby across
fifteen years of Konami binaries: it needs to know which game a player is
in well enough to refuse cross-title matches, and nothing more specific than
that ever appears - no packet ids, no field names, no framing, no era. The
doc comment on `model.rs` states the discipline ("Nothing here refers to
packets, byte offsets or framing") and it holds under inspection.
**(opinion: this is worth calling out positively - this is what the earlier
architecture docs asked for, and it was actually built that way, not just
described that way.)**

### Duplicated concepts - checked for, mostly not found

The brief asked specifically about quick-match reservation vs. room seat,
notices, match state across eras, and groups vs. clans vs. communities. All
four turn out to be a single mechanism, not two:

- **Quick match is one reservation mechanism, not two.** `Command::QuickMatch`
  reserves a room; the client is told which one via
  `Message::QuickMatchFound`/`GetQuickMatch` and **joins it through the
  ordinary room-join path**, which is why the doc comment on
  `Command::QuickMatch` says this "adds no membership rules of its own"
  (`command.rs:224-229`). There is no second, parallel notion of "a seat a
  quick match holds" distinct from "a seat in a room" - a reservation *is* a
  room a connection has not yet formally joined, tracked the same way a room
  membership is, released the same way on disconnect
  (`world.rs:2264-2266`, `release_quick_match` inside `on_disconnected`).
- **Notices are one mechanism with a channel discriminator, not two.**
  `Command::SendNotice`/`Message::NoticeReceived` carry a `NoticeChannel`
  enum (`Sync` or `System`) precisely because PES 2021 has two wire streams
  for what is structurally the same delivery
  (`command.rs:855-862`); PES 2013 only ever uses `Sync`. One command, one
  handler path in the World, a title-profile-level choice of which watch to
  push it on (`pes2021_world.rs:274-281`). Not a duplication.
- **Match state is one struct shared by both lifecycle styles.**
  `MatchState` on `Room` (`model.rs:663-706`) is mutated both by the
  fixed-binary era's server-driven lifecycle (`on_start_match`,
  `on_select_team`, `on_assign_sides`, `on_report_goal`, ...) *and* by the
  key-value era's client-reported `on_report_match`
  (`world.rs:2073-2191`, confirmed reading the goal/period/score logic
  directly against the same `m.home_goals`/`m.state`/`m.score()` fields the
  fixed-binary handlers use). One era drives the state machine from the
  server side and the other reads it off client reports, but there is one
  state machine, not two independently-evolved ones.
- **Groups vs. clans is one model with two addressing schemes, and the
  code says so.** `crate::groups::Groups` is the actual group store (roles,
  membership, applications); `crate::world::clans` is explicitly "The group
  model is the one the other titles use [`crate::groups`]; what is here
  resolves a leader to a group, keeps invitations that survive a
  disconnect, and answers the richer reads those screens make"
  (`crates/pes-world/src/world/clans.rs:1-10`). PES 2021 addresses a group
  by its leader's profile id rather than by a group id because that is what
  its client sends (`CMD_...` naming a `leader`, not a `group_id`,
  documented at `command.rs:376-381`), and `clans.rs` is the resolution
  layer for that addressing scheme, not a second group concept.
- **Communities (PES 2013) are the same `Groups` store too**, joined
  without approval rather than by application
  (`Command::JoinGroup`/`FoundGroup`, `command.rs:415-420`, both explicitly
  documented as thin variants of the ordinary group-creation/join path).

**(opinion, on all five: this is good domain modelling.** The brief's
premise - that these might have quietly forked into parallel concepts, the
way `TeamSelected` silently went unrendered in two title profiles for months -
turns out not to have happened here. The one place a genuinely separate
concept was warranted (PES5's challenge-then-enter flow vs. PES6's
walk-straight-in flow) is modelled as a genuinely separate command sequence
(`Command::Challenge`/`RespondToChallenge`/`CancelChallenge`,
`command.rs:207-221`), not bolted onto the ordinary join path with a flag.)

### Enum growth

Counted directly from `crates/pes-world/src/command.rs`:

| Enum | Variants |
|---|---|
| `Command` | 116 |
| `Message` | 119 |
| `Operation` | 108 |
| `Reject` | 54 |
| `Event` | 35 |

**(observed, counted by parsing the file's enum bodies.)** These are large,
and `command.rs` itself is 1374 lines, but the growth looks organic rather
than pathological: `Operation` tracking `Command` almost 1:1 (108 vs. 116) is
expected, since `Operation` exists specifically so a `Reject` can name what
it refused (`command.rs:888-892`) and nearly every command can fail in a
nameable way. `Message` slightly exceeding `Command` (119 vs. 116) is also
expected - several commands produce two messages (an acknowledgement to the
sender plus a broadcast to the room, documented deliberately at
`Message::ParticipationAcknowledged`, `command.rs:749-759`, precisely
because collapsing the two silently dropped one of them in an earlier
version). **The concerning number is not any of these - it is that `Event`
(35) is a third the size of `Command`/`Message`, which is correct**: an
`Event` is a durable fact, and most commands (chat, peer address lookups,
list requests) produce none. Where this could still go wrong is silently,
the way `TeamSelected` did (documented in `CONTRIBUTING.md` as a message no profile
rendered for months) - and the guard for that specific failure mode,
`pes-era-fixedbinary/tests/silence.rs`, exists for `Message` against title
profiles. **There is no equivalent guard asserting every `Event` variant is
handled by `apply_event` in `pes-storage-sqlite`** (checked directly:
6 of 35 variants - `PlayerOnline`, `PlayerOffline`, `RoomCreated`,
`RoomClosed`, `ChatPosted`, `MatchStarted` - fall through to a wildcard arm,
`crates/pes-storage-sqlite/src/lib.rs:1159-1163`, which is correctly
commented as deliberate ("Presence, room and chat events are not
persisted... describe live state rather than durable facts") rather than an
oversight). **(opinion: the current state is fine because the omission is
documented and looks intentional on inspection, but there is no test that
would catch a *future*, accidental omission the way `silence.rs` catches one
for `Message`. Cheap to add - see section 4.)**

### Ids: `ProfileId` as `i32` vs. 64-bit platform ids

`ProfileId` is a signed 32-bit newtype (`crates/pes-world/src/ids.rs:43-46`),
and PES 2021 authenticates via Steam, whose account ids are 64-bit
(`SteamID64`, e.g. the observed `76561198101724527` in
`pes2021_world.rs:139`). The handler resolves this by taking the low 32
bits: `(platform.parse::<u64>().ok()? & 0xffff_ffff) as i64` then narrowing
to `i32` for the `ProfileId` (`pes2021_world.rs:141-142,151`). **(observed)**
The comment justifies this as matching what the client itself does - "the
low 32 bits of the Steam id, which is the `pid` the client then names itself
by (observed: 76561198101724527 and 141458799)" - i.e. this is not a
liberty this project is taking, it is reproducing a truncation Konami's own
client performs and then uses as the wire identifier. **That makes it
correct as a protocol fact, and it does not make the collision risk go
away**: two distinct `SteamID64`s that agree in their low 32 bits (a
roughly 1-in-4-billion chance per pair, not negligible at any real
population size over years of operation) would be assigned the same
`ProfileId`, and nothing in `AccountStore` currently checks for that
collision before treating a resolved pid as a unique player. **(opinion:
worth a comment at the `AccountStore` insertion point flagging this as a
known, low-probability, unhandled collision - not worth engineering around
before it is observed, per this project's own stated preference for the
corpus over hypothetical hardening, but worth being visible rather than
silent.)** `UserId` is `u32` (`ids.rs:41-42`) and inherits the same
constraint by the same path, since PES 2021 accounts are built directly
from the truncated pid (`pes2021_world.rs:145-150`).

### Persistence coverage vs. what the World holds

Already covered above (`Event` table): 29 of 35 `Event` variants are
projected into SQLite (`crates/pes-storage-sqlite/src/lib.rs:806-1163`), and
the six that are not are presence/room/chat events explicitly documented as
not worth persisting. **(observed)** What's worth separately noting: the
World's per-process, in-memory-only state - `Session` (who is connected to
what right now), room occupancy, match-in-progress state, quick-match
queues - has **no** persistence path at all, by design (only the durable
facts derived from it, via `Event`, are logged). That is the correct split
for a server whose restart behaviour is "reconnect and re-authenticate,"
which is what every title in this family actually does, and nothing in the
code suggests an attempt to persist live session state that then had to be
walked back. **(opinion: no finding here, stated for completeness since the
question was asked directly.)**

---

## 4. Prioritized refactoring plan

Ordered by (risk of the underlying bug) × (cost to fix), cheapest and
highest-value first. Every step is written to keep `cargo test --workspace`
green throughout - none require touching wire layouts, so none should move
any `Support` level backward. Effort is a rough guess at focused work, not a
schedule.

### Do now (each under a day, no design risk)

1. **Fix the four connection-keyed leaks by hand.** Add `.remove(&conn)` (or
   equivalent) to `players()`/`matches()` in `pes2021_world.rs`,
   `client_views()` in `bridge.rs`, and the room-view state in
   `pes2021_rooms.rs`'s `SHARED`, triggered wherever each handler currently
   learns about a connection's commands - the natural hook is
   `world_side_effect` matching `Command::Disconnected`, or (cleaner, since
   these are keyvalue-crate concerns) teaching `ContextHandler` an optional
   `fn on_disconnect(&self, conn: ConnId)` the service calls when it sees the
   World's `Command::Disconnected` pass through. **Effort: half a day.** Add
   a test that opens N connections, sends the commands that populate each
   map, disconnects all of them, and asserts each map is empty - this is the
   "spawn the real thing and watch for the failure the contributor guide already
   describes" pattern (`pes-server/tests/startup.rs` is the existing
   template for "test what actually happens," not what the code looks like
   it does). **Effort: half a day**, and it is the cheapest guard against
   the single most concrete bug this review found.

2. **Add an `Event` coverage guard**, structurally identical to
   `pes-era-fixedbinary/tests/silence.rs`: construct one sample of every
   `Event` variant, feed it through `apply_event`, and assert either it
   changed the database in an expected way or it hit the documented
   wildcard arm - with the wildcard arm's allowed variant list stated in the
   test itself, so a *new* `Event` variant that falls through silently fails
   the test instead of silently losing data. **Effort: half a day.**

3. **Route the scattered `title == X` facts through `TitleSpec`.** Add
   fields for `player_data_as_record`, `server_env_as_text`,
   `handshake_login`, `engine_generation` (adjust names to fit the existing
   naming style) to `TitleSpec` or a KeyValue-era-specific sibling struct,
   and change the five or six call sites in section 1/2 to read the field
   instead of matching `title`. **Effort: one day**, almost entirely
   mechanical, and it is the change most likely to prevent a *future*
   instance of the same pattern (the next contributor copies the existing
   style, which after this change is "add a field," not "add a branch").

### Do soon (a few days each, some design judgment)

4. **Replace `Chain<A, B>` with a `Vec<Box<dyn ContextHandler>>`.** This is
   the highest-value structural change in the review, because it directly
   addresses the ordering-is-invisible risk (section 2) and removes the
   hand-written recursive boilerplate in `service.rs:265-358`. Sequencing:
   introduce the new type alongside `Chain` (do not delete `Chain` yet),
   port `pes2021.rs`'s ten-deep chain first since it is the worst offender
   and the best-tested (has its own `#[cfg(test)]` module), confirm
   `cargo test -p pes-era-keyvalue` still passes with identical behaviour
   (a test that runs the *old* chain and the *new* one against the same
   corpus of requests and diffs the replies is worth writing temporarily and
   deleting once trust is established), then port `menu.rs`'s chain, then
   delete `Chain` once nothing references it. **Effort: two to three days**,
   most of it verification rather than writing the new type, which is
   small. **Do this before adding an eleventh handler to either chain** -
   every day it is deferred is a day in which the next feature makes the
   type one level deeper and the eventual port that much larger a diff.

5. **Build the shared `ConnScratch<T>` abstraction in `pes-runtime`**
   (sketch in section 2) and migrate the four fixed leaks from step 1 onto
   it, so the *next* per-connection scratch state a title handler needs
   does not reintroduce the pattern. **Effort: one day**, after step 1
   already did the harder work of finding every call site that needs
   cleanup.

6. **Extract the shared match-report parsing PES 2013 and PES 2021 both
   use** (currently `pes2021_world.rs` calling into `pes2013_match.rs` by
   name, section 1 item 2) into a module named for what it does rather than
   for either title - `match_report.rs` or similar - leaving both title
   modules as thin callers. **Effort: half a day**, pure rename-and-move,
   no behaviour change, so it is safe to do whenever convenient and does
   not block anything else here.

### Consider, not urgent

7. **A composition-root registry in `pes-server/src/main.rs`** so that
   adding a title does not require finding every `match title { Title::X =>
   ... }` arm in the binary (`main.rs:799-801,824-825`, etc.) and adding a
   new one. This is real but lower priority than items 1-6: the composition
   root is supposed to have *some* per-title wiring (it is where titles
   become listeners), and turning every arm into a table lookup trades a
   handful of `match` arms for a `Box<dyn TitleProfile>`-based registry that
   is a larger, riskier change for a problem that currently costs an
   afternoon per new title, not a recurring bug. **Effort: three to five
   days if attempted; recommend deferring until a fourth or fifth title
   actually goes through the composition root, so the registry's shape is
   driven by real repetition rather than guessed in advance** - the same
   argument `docs/pes-multi-version-architecture.md` already made about not
   building the heterogeneous service abstraction before it was needed, and
   it applies here for the same reason.

### What NOT to change

- **Do not split `pes-era-keyvalue` into per-generation crates.** Section 1
  explains why: the shared handler code between PES 2013 and PES 2021 is
  real, not superficial, and a split now would either duplicate it or leave
  one crate depending on the other for most of its behaviour. Revisit only
  after PES 2017/2021 (now `Support::Verified`) have been compared with more titles and the shape of what is
  actually generation-specific versus shared has settled against capture
  evidence rather than today's guess.
- **Do not touch any record layout, codec, or framing code as part of this
  plan.** None of the four questions this review answers implicate wire
  correctness, and every recommendation above is either additive (a new
  test, a new field, a new type alongside the old one) or a like-for-like
  structural replacement verified against the existing corpus tests before
  the old code is removed. Nothing here should move a title's `Support`
  level backward, and nothing here is a reason to delay title work to do
  cleanup - items 1-3 are half-day-to-one-day tasks precisely so they do not
  compete with it.
- **Do not build the `ConnScratch` abstraction (item 5) before fixing the
  four existing leaks by hand (item 1).** Building the general mechanism
  first and migrating onto it in one step is a larger, riskier diff than
  fixing the immediate bug and then generalizing once the fix is proven -
  the same "corpus before generalization" discipline this project already
  applies to protocol work applies here too.
- **Do not add a third `Era` variant, or otherwise change
  `pes_proto::title::Era`.** Section 1's answer to "should 2017/2021 be
  their own era" is no, and the body-encoding difference they do have
  (`BodyFormat`) is already correctly modelled as a parameter rather than a
  taxonomy node.
