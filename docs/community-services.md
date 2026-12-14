# Registration, friends and groups: the pluggable community layer

**Status.** Sections 1 and 1b (the server never sees a password, and how the
credential is derived) describe the protocol and are current, as are the
friends model in section 4 and the event and authority types in section 5 that
`pes-world` implements. The rest is a design record, not built: the crates
`pes-panel`, `pes-community-ref` and `pes-community-http` and the traits
`CredentialScheme` and `CommunitySource` do not exist, and the open questions
and the build order below are as written when the design was made.

Short answer to the question: yes, and it should be a documented HTTP contract
with a reference implementation, not a Rust trait alone. A forum operator who
wants to bridge SMF should be able to implement the contract in PHP inside their
forum without touching our code. The Rust trait exists so that a single-binary
deployment with no forum still works.

But the design is constrained by something in the protocol that has to be
stated first, because it rules out the obvious approach.

## 1. The server never sees a password

The PES6 login packet carries a Blowfish-ECB encrypted payload. One way to
authenticate (inferred) hex-encodes **ciphertext bytes 32 through 48** and
looks that string up in a table of stored digests, never decrypting the
payload for authentication.

The stored value can be computed at registration, in the browser:

```
hash = MD5( serial padded to 36 bytes with NULs + username + "-" + password )
```

(Observed 2026-09-29: a real PES6 client sends `MD5(key padded to 36 ‖
password)` with no username; see `docs/pes5-pes6-reference-facts.md` 5.7.)

Which is convenient, because it is exactly the seam an SMF integration needs.

### One more finding worth recording

The *decrypted* payload carries a second digest at bytes 48 through 64, the
roster hash. It is a checksum of the player's team data. A server can enforce
that two players in a match have matching roster hashes and cancel the match
when they do not. That is the anti-cheat mechanism
for edited squads. We do not implement it. It belongs in the match phase work
rather than here, but it needs recording somewhere, so it is here.

## 1b. How PES 2010-2013 does it, and what the panel has to be

The PES 2010-2013 client authenticates **over HTTP** before the binary
protocol starts (inferred). It posts to `/gameid_auth` with a game id and a
password digest, and the server compares it and opens a short-lived login
window bound to the remote address that the later binary login has to match.

The digest is `MD5(ASCII(password))`, computed by the client. The server stores
that digest and compares it. Registration is a web form on the same service.
Constraints chosen here: game id at most 32 characters, password at most 16
characters, restricted to printable ASCII because the encoding the game uses
for the bytes it digests is unknown and every candidate encoding agrees within
`0x20`-`0x7e`. Accepting anything wider produces an account that registers
cleanly and can never log in, which is exactly the failure a server operator
cannot debug.

The binary login then uses a real challenge-response,
`MD5(credential || challenge || gameId)`, so the stored digest is a shared secret
rather than something replayed verbatim on the wire. That is better than PES6,
which replays the digest as a bearer token on every login.

### The pattern underneath both

| | PES5 / PES6 | PES 2010-2013 |
|---|---|---|
| Player types in game | serial, username, password | game id, password |
| Client sends | `MD5(serial padded to 36 ‖ username ‖ "-" ‖ password)` | `MD5(password)` over HTTP, then a challenge response |
| Server stores | that digest, hex | that digest, hex |
| Server verifies by | equality on the digest | equality, then challenge-response |
| Where registration happens | a web page | a web page |
| Plaintext password reaches the server | never | never |

Two titles, six years apart, and the same three properties hold. The server
stores a digest and compares it, the digest is derived from things the player
types into the game, and registration is on the web because the protocol has no
way to do it.

**So the account and the game credential are different objects, and always have
been.** The simplest model of a person for these titles is a row that
holds a digest. What is missing is the layer above: one person, many game
credentials, one or more per title.

That is the panel.

## 2. Three planes, not one

"Registration and friends" is really three different problems with different
latency requirements. Conflating them is how a design ends up putting an HTTP
call to a forum on the packet path.

| Plane | Question it answers | Latency budget | Where it runs |
|---|---|---|---|
| **Identity** | Who is this credential? | Once per login, tens of milliseconds acceptable | Connection task, off the World |
| **Community** | Who are this player's friends, groups, blocks, messages? | Once per login for the snapshot, then microseconds per read | In-memory read model inside the World |
| **Presence** | Which of them are online right now, and who needs telling? | Every login and logout, microseconds | World, synchronous |

Identity already exists. `IdentityProvider` resolves a credential to an account
and has memory, SQLite, chaining, caching and Steam-validating implementations.
Nothing about it changes.

Presence is already in the World, as `Event::PlayerOnline` and
`Event::PlayerOffline`. What it lacks is the reverse index needed to answer "who
should be told that this player came online".

Community is the new part.

## 3. Where community state lives

The rule that keeps this fast is that **reads never leave the process**. A friend
list read at `0x4580` must not become an HTTP request, and a presence
notification must not become a database query.

So the social graph lives in memory inside the World, and the external system is
a source and a sink rather than a query path.

```
                    login                    logout
                      |                         |
   IdentityProvider   |                         |
        resolve       v                         v
   ----------->  [ snapshot ]              [ evict ]
                      |                         ^
                      v                         |
              +-------------------------------------+
              |   World: social read model          |
              |   scoped to ONLINE accounts only    |
              +-------------------------------------+
                      |  commands in, events out
                      v
                 [ WAL ]  --->  projector  ---> Storage (SQLite, ...)
                                    |
                                    +---------> CommunitySink (SMF, ...)
```

Two properties make this cheap.

**The read model holds only online players.** A friend list is loaded when a
player logs in and dropped when they log out. A group's roster is loaded when its
first member appears and dropped when its last member leaves. The database can
hold a hundred thousand accounts and the resident set still scales with
concurrent players, which is the number the 1 GB target cares about.

**Mutations reuse the existing pipeline.** Adding a friend is a `Command`, which
produces an `Event`, which goes through the write-ahead log to the projector,
which hands it to every configured sink. That is the same path match results
already take. Nothing new is invented.

That second point is worth stating plainly, because it is the main design
decision here:

> Friends and groups do not need a new mechanism. They need new events on the
> existing one.

`Storage::apply(seq, batch)` is already batched and idempotent by sequence
number, and the projector already retries a failing backend while the WAL holds
the data. An SMF bridge is a `Storage` implementation that ignores the event
kinds it does not care about. It gets crash safety, batching and retry for free,
and an unreachable forum costs synchronization rather than gameplay.

### Memory cost

Rough sizing at the 2000-player target, to check this does not break the budget.

| Structure | Size | Note |
|---|---|---|
| Friend edges, forward | 2000 × 50 × 8 bytes = 800 KB | 50 friends is generous for this playerbase |
| Friend edges, reverse | 800 KB | Needed for presence notification |
| Block edges, both directions | ~200 KB | Block lists are short |
| Group rosters | 2000 × 8 bytes plus per-group overhead | Only groups with an online member |
| Inbox, headers only | 2000 × 20 × 64 bytes = 2.5 MB | Bodies fetched on demand |

Under 5 MB against an estimated 82 MB total. The one to watch is the inbox, which
is why message bodies should be fetched on read rather than held. It is also the
only community structure whose size is unbounded by the playerbase.

## 4. Modeling: friends are between people, not save slots

An account holds up to three profiles. Friend edges between **profiles** would
mean friending one of their three save slots
and not seeing them online under the other two.

That is worth diverging from. Store friend edges between **accounts**, and expand
them to profiles when rendering the wire response. A player friended a person,
not a save slot, and this is also the only mapping that makes sense against a
forum, where a buddy is a member and members have no concept of profile slots.

The wire format does not care. `0x4580` returns profile ids, so the expansion
happens at render time, which is where every other domain-to-wire difference
already lives.

Same for blocks, groups and the inbox. All account-scoped internally,
profile-scoped on the wire.

One consequence to accept deliberately: friending any of a player's profiles
friends the person. If someone wants to be anonymous on a second profile, this
design does not let them. A profile-level model would, at the cost of the
forum mapping making no sense. The person-level model is the right trade for a
community-operated server, and it should be documented rather than discovered.

## 5. The traits

Three, of which two exist.

### `IdentityProvider`, unchanged

Already implemented. Resolves a credential to an account. Called from the
connection task, never from the World.

### `Storage`, gaining community events

`Event` grows the community kinds. Existing implementations ignore what they do
not handle, which the idempotence contract already permits.

```rust
pub enum Event {
    // existing
    PlayerOnline { .. },
    MatchCompleted { .. },

    // new: friends
    FriendRequested  { from: UserId, to: UserId },
    FriendAccepted   { from: UserId, to: UserId },
    FriendDeclined   { from: UserId, to: UserId },
    FriendRemoved    { from: UserId, to: UserId },
    PlayerBlocked    { by: UserId, target: UserId },
    PlayerUnblocked  { by: UserId, target: UserId },

    // new: groups
    GroupCreated     { group: GroupId, by: UserId, name: Name },
    GroupJoined      { group: GroupId, user: UserId },
    GroupLeft        { group: GroupId, user: UserId },
    GroupKicked      { group: GroupId, user: UserId, by: UserId },
    GroupRoleChanged { group: GroupId, user: UserId, role: GroupRole },
    GroupDisbanded   { group: GroupId, by: UserId },

    // new: messages
    MessageSent      { from: UserId, to: UserId, subject: String },
    MessageRead      { message: MessageId, by: UserId },
}
```

### `CommunitySource`, new

The only genuinely new trait, and it is a read and refresh path rather than a
write path.

```rust
/// Who owns a piece of community state.
pub enum Authority {
    /// This server owns it. In-game mutations apply and are pushed out.
    Local,
    /// An external system owns it. In-game mutations are REFUSED, with a
    /// message pointing the player at the web front end.
    External { manage_url: Option<String> },
    /// Both. In-game mutations apply locally and are forwarded; the external
    /// system wins on conflict at the next refresh.
    Mirrored,
}

pub enum Domain { Friends, Blocks, Groups, Messages }

pub trait CommunitySource: Send + 'static {
    fn authority(&self, domain: Domain) -> Authority;

    /// Everything the World needs about one account, fetched at login.
    /// Called on the connection task, so a slow source delays one login.
    fn snapshot(&mut self, user: UserId) -> Result<Snapshot, CommunityError>;

    /// External changes since a cursor. Called on a timer, off the hot path.
    fn poll(&mut self, since: Cursor) -> Result<(Cursor, Vec<Delta>), CommunityError>;
}
```

`Authority` is the part that matters and the part a simpler design would miss. If
SMF owns the buddy list, an in-game friend request must be **refused with a
reason**, not silently dropped or applied and then overwritten at the next sync.
We already have the mechanism: every operation has its own reply packet and its
own refusal path, so `Reject::ManagedExternally` renders as a refusal on
`0x4505` rather than as a hang.

A deployment picks per domain. Friends from the forum, groups owned in game, is a
perfectly reasonable configuration and the design should not fight it.

## 6. The panel

The centerpiece. One web application, behind a login, where a person manages
their game credentials. It replaces the "registration page" in the previous
version of this design, because registration is only the first thing that
happens there.

### The model

```
        Identity                Credentials                 Titles
   +----------------+     +-------------------+
   |  Panel account | --> | "Desktop"  PES6   | -----> pes6 login  0x3003
   |  or SMF member |     | "Laptop"   PES6   | -----> pes6 login  0x3003
   |                | --> | "Main"     PES2013| -----> /gameid_auth
   |                | --> | "Main"     PES5   | -----> pes5 login  0x3003
   +----------------+     +-------------------+
```

One identity holds many credentials. Each credential is named, scoped to one
title, independently revocable, and carries a last-used timestamp and the address
it was last used from. This is the SSH key and API token model, and it is the
right one because the failure it protects against is real: a shared credential on
a friend's machine that later needs cutting off without disrupting the owner.

Multiple credentials per title matter for the same reason. A player with a
desktop and a laptop should not have to share one, because sharing one means
losing both when one leaks.

### The username is the person's; only the secrets are generated

Split the digest inputs by what they are for.

**The username identifies the person, so it is their own.** It is their panel
username, or their SMF username on a forum-backed deployment. It is stable across
every credential they hold for a title, it is what they tell an operator when
they need help, and it is what an operator sees when banning someone. Generating
it would break all three, and would leave the player holding a string that means
nothing to them.

**The serial and the password are secrets, so the panel generates them.** Neither
carries identity. The player never needs to recall either, and both should be
different on every credential they hold so that revoking one machine does not
affect another.

So a generated PES6 credential is a serial and a password shown once against a
username the player already has:

```
  Username    player1                    (your account username, always the same)
  Serial      K7M2 QW9X RT4B HF6N CPD3   (generated, shown once, never stored)
  Password    henry14-pirlo21            (generated, shown once, never stored)
```

The player copies three fields into the game, of which they already know one.

**Player-chosen stays available.** The panel takes a password the player wants to
type and stores the resulting digest. Necessary for anyone migrating an existing
an existing credential, for people who would rather pick their own,
and possibly as the default if the game turns out not to remember the password
between launches. The username is still theirs either way, and the panel says
plainly that the game password must not be the forum password. The next
subsection explains why that is not negotiable.

Generating the secrets rather than asking for them removes password reuse between
the forum and the game, which matters because the game digest is a bearer token
and whoever holds the database holds it. It removes the class of support request
where what the player typed in the panel does not exactly match what they typed in
the game. And it makes revocation meaningful, since a generated password is not
something the player has memorized and will simply re-enter.

Show the secrets once, with a copy button, and never again. Regeneration replaces
them, and the username stays put.

### Why the game password cannot be the forum password

The obvious simplification is to let SMF verify the password, so the player has
one password for the forum and the game. It does not work, and the reason is
worth writing down because it will be proposed again.

**SMF cannot verify what the game sends.** The game sends
`MD5(serial ‖ username ‖ "-" ‖ password)`. SMF stores a password hash of its own,
believed to be `SHA-1(lowercase(username) ‖ password)` in 2.0 and bcrypt in 2.1,
though that should be checked against a real install. Neither can be derived from
the other. There is no computation that takes our digest and produces something
SMF can check, in either direction. Verification at login time is a dead end.

**The panel could do it, and that is the dangerous part.** If the panel asks for
the forum password directly rather than using SSO, it holds the plaintext for a
moment and can derive the game digest from it. That would work. It should not be
done, for three reasons.

The first is the serious one. The stored digest is unsalted MD5 over a string
whose other components, the serial and the username, are sitting in the same
database. An attacker who takes our database gets, for every player, a single
unsalted MD5 with a fully known structure and one unknown field. That is an
offline cracking target measured in billions of guesses per second on commodity
hardware. A forum password that was safe behind bcrypt becomes trivially
recoverable **because of a decision we made**. Breaking a forum's password
security is not something a game server should do to it.

The second is that it undoes the SSO. The whole value of the signed-redirect
design in section 7a is that the panel never sees a forum password. A panel that
asks for one is also training players to type their forum password into a page
that is not the forum, which is the exact habit that makes phishing work.

The third is that it breaks silently on rotation. If a player changes their forum
password, the stored game digest keeps working with the old one. Changing a
password would no longer revoke access, which is the one thing changing a password
is for.

So the game password stays distinct from the forum password. The panel says so on
the form, and defaults to generating one.

### Do not store the serial

Before choosing a password format, there is a bigger change to make, because it
decides how much the password format matters.

A server does not need to store the serial alongside the hash. For PES6 the login path compares the digest and nothing else; the
serial exists only as an input to it. So the panel can generate the serial, derive
the digest, show the serial once, and **never store it**.

That changes the threat model completely.

| Stored | What a database leak gives an attacker |
|---|---|
| Digest and serial | An unsalted MD5 with one unknown field, the password. Crackable at billions of guesses per second |
| Digest only | An unsalted MD5 with two unknown fields, the serial and the password. The serial alone is 20 characters of `[A-Z0-9]`, so roughly 103 bits. Not crackable |

The serial carries more entropy than any password a person would tolerate, so
withholding it does more for security than any password policy could. The password
stops being the thing standing between a leaked database and every player's
account.

The cost is that a lost credential cannot be recovered, only replaced. That is the
SSH key model, it is the correct behavior, and the panel already supports it:
generate a new credential, revoke the old one. An operator who cannot tell a
player their serial is a feature.

Migration from an existing database still works, because only the digest is
needed. Stored serials can be dropped on import.

This does not help PES 2010-2013, where the stored value is `MD5(ASCII(password))`
with nothing else mixed in. There the password is the only secret, which is why
the two titles get different answers below.

### Passphrase or random string, per title

A passphrase is the right call where something else carries the entropy, and the
wrong call where the password is the only secret. Both cases exist here.

**PES5 and PES6: player names and shirt numbers.** With the serial unstored, the
digest is uncrackable regardless of the password, so the password only has to
resist online guessing against a rate-limited login. That leaves memorability as
the thing to optimize, and for this audience a footballer and a number is more
memorable than any generic wordlist.

```
  Username    player1
  Serial      K7M2 QW9X RT4B HF6N CPD3   (shown once, never stored)
  Password    henry14-pirlo21            (shown once, never stored)
```

Two name-number pairs from a curated list of 1024 surnames gives about 33 bits,
which is far past what a rate-limited online attack reaches, and it reads as
something a person can hold in their head for the thirty seconds between the panel
and the game.

Four rules for the wordlist, and the first is the one that is easy to get wrong.

**The number must be random, not the player's real shirt number.** Pairing
`zidane` with `5` because that is what he wore is more charming and destroys the
number's entropy completely, since it becomes a function of the name. Every pair
would be worth 10 bits instead of 16.6. Randomize it, and accept that the result
occasionally looks wrong to someone who knows the sport.

**ASCII only, so the list is curated rather than scraped.** The digest is over
ASCII bytes, and a large share of football surnames carry diacritics: Özil,
Müller, Ibrahimović. Transliterating them invites exactly the mismatch this whole
design is trying to avoid, where a player types the accented form they recognize
and the digest comes out different. Restrict the list to names that are already
plain ASCII rather than folding accented ones into it.

**Cap surnames at eight characters.** Two pairs then fit in at most 21 characters
including the separator, which keeps room under whatever the client's field limit
turns out to be. It also rules out the long ones people mistype.

**Curate for the obvious.** A generated password should not hand someone a name
that reads as an insult or a currently contentious figure. This is a one-time pass
over a list of a thousand entries, and skipping it is the kind of thing that
produces a screenshot on a forum.

The list is a data file, and it is the only part of this that carries any
maintenance. A thousand surnames of retired and current players is a stable set
that does not need updating with transfers.

**PES 2010-2013: random string, not names.** The stored value is unsalted MD5 of
the password alone, so nothing else carries entropy and the password is the whole
secret. `henry14-pirlo21` fits the client's 16-character limit, which makes this
tempting, but 33 bits against an unsalted MD5 falls in well under a second on one
GPU. Use the full 16 characters of random printable ASCII, which is around 100
bits and the best the format allows.

The difference between the two titles is not a style choice. It is that PES6 has a
second secret and this generation does not.

This is exactly what the `CredentialScheme` seam is for. Each title declares its
own password constraints and its own generator, so the difference lives in one
implementation per title rather than in a branch inside the panel.

**Transcription rules for anything generated.** The player copies these by hand
often enough that it matters. Exclude `0`, `O`, `1`, `I` and `l` from generated
serials, since the PES6 serial alphabet is `[A-Z0-9]` and those pairs are the ones
people get wrong. Group the serial into blocks of four for reading, and strip the
separators on submission. Use a hyphen
between passphrase words, since it is printable ASCII and survives every encoding
question raised earlier.

**Open question (design record).** The maximum password length the PES6 client accepts is
unknown. A minimum of three characters and no maximum tells us nothing about
the game's own input field. Two
name-number pairs run to about 21 characters and could be cut short, which would
produce a credential that registers cleanly and never authenticates. Measure the
field before shipping this format, and fall back to one pair plus digits if it is
tight. This joins the client-test list in `STATUS.md`.

### Whether the generated password is a UX problem

Open question (design record), and it is worth settling before the panel is built rather than
after.

A generated password is fine if the game remembers it between launches, and
annoying if the player retypes it every time. **We do not know which.** Nothing on
the server side reveals it, because the client sends the same digest either way.

Test it directly: log in, quit, relaunch, and see whether the credential fields
are still populated. It takes five minutes with a real client and settles the
default.

If the game does remember, generate the password and show it once. If it does
not, let the player choose one, still distinct from their forum password, so it is
memorable enough to retype. The security property that matters is that it is not
the forum password, not that it is random.

The same question applies to PES 2010-2013, where reuse would be worse still: that
client posts `MD5(ASCII(password))` over HTTP, an unsalted MD5 of the raw password
with nothing else mixed in. A reused forum password there is one rainbow-table
lookup away from recovered.

### Deriving a game username from a forum account

The game username has to survive the digest, so it is constrained by what the
client will accept: three or more characters, alphanumeric only (inferred). SMF display names allow spaces, punctuation and non-Latin characters, so
the two do not always line up.

The panel derives a candidate and lets the player confirm it:

1. Take the forum's display name.
2. Strip everything outside `[A-Za-z0-9]`.
3. If the result is shorter than three characters, or collides with a username
   already taken on this deployment, show it as an editable field with the
   problem stated rather than silently appending digits.
4. Once accepted, it is fixed for that account and shown on every credential.

The important part is step 3. Silently mangling someone's name into
`player2` is the kind of thing that produces a support request six months later
when they cannot remember which variant they were given.

**The username never travels on the wire.** The server looks up only the digest;
the username exists solely as an input to it. So uniqueness is our own
bookkeeping rather than a protocol requirement, which is why several credentials
belonging to one person can share a username without any conflict. A schema
with one row per credential would put a unique constraint on the username. We
model an account holding many, so the constraint belongs on the account.

### The derivation is per title

This is the part that makes the panel more than a form. Each title derives its
credential differently, so each needs its own generator and its own validation
rules, and both have to match what the client will actually compute.

| Title | Player enters in game | Panel stores | Panel constraints |
|---|---|---|---|
| PES5, WE9 | serial, username, password | `MD5(serial padded to 36 with NULs ‖ username ‖ "-" ‖ password)` hex | serial 20 chars `[A-Z0-9]` generated, username 3+ alphanumeric from the account, password generated |
| PES6, WE2007 | serial, username, password | same derivation | same |
| PES 2010-2013 | game id, password, install serial | `MD5(ASCII(password))` hex, plus the serial stored separately as `regCode` | game id is the account username, at most 32 chars; password generated, at most 16, printable ASCII only |

The account username plays the same role in both generations, under different
names. PES5 and PES6 fold it into the digest as `username`; PES 2010-2013 sends
it as `gameId` and looks the account up by it. Either way it is the person's, not
the panel's to invent, and it is the one field an operator can act on.

The printable-ASCII rule for PES 2010-2013 is not cosmetic. The encoding the game
uses for the bytes it digests is unknown, and within `0x20`-`0x7e` ASCII, UTF-8,
CP1252 and Shift-JIS produce identical bytes. Accepting anything wider produces an
account that registers cleanly and can never log in, which is unreportable from
the player's side.

So the trait:

```rust
/// Derives a game credential from what a player will type into a given title.
pub trait CredentialScheme: Send + Sync {
    fn title(&self) -> Variant;

    /// Fields the panel must show for this title.
    fn fields(&self) -> &[Field];

    /// Generate the secret fields, given the account's fixed username.
    /// `None` for titles where the panel cannot mint one, in which case the
    /// form is player-chosen only.
    fn generate(&self, username: &GameUsername, rng: &mut dyn RngCore) -> Option<Inputs>;

    /// Reject anything the client could not reproduce. Runs before derivation,
    /// because a digest over rejected input is a credential that can never work.
    fn validate(&self, inputs: &Inputs) -> Result<(), Vec<FieldError>>;

    /// The stored form. Must be exactly what the title's login path compares.
    fn derive(&self, inputs: &Inputs) -> StoredCredential;
}
```

Adding a title means adding one implementation. The panel enumerates the
registered schemes and renders a card per title, so a deployment serving only
PES6 shows one card and nothing about the others. That is the seam: a title we
have not reverse engineered yet is a scheme that is not registered, not a
hardcoded branch in a form.

### Where the derivation runs

The digest can be computed in the browser, so the password never reaches the
server, or the form can post the plaintext over HTTPS and hash server-side.
Deriving it in one place server-side is the only way to be certain it matches
what the client will present.

Do it server-side, in one place, and default to generated credentials so there is
usually no player-supplied password to protect in the first place. Browser-side
derivation buys little here, because the value being protected is the digest
rather than the password, and the digest has to reach the server either way. It
costs a second implementation of every derivation in JavaScript that must stay
byte-identical to the Rust one, which is a real source of the exact bug this
whole design is trying to avoid.

For the player-chosen path, require HTTPS and say plainly on the form that the
password is used only to compute a game credential and is not stored.

### Panel authentication is pluggable

The panel's own login is a seam, and it is the seam SMF plugs into.

```rust
pub trait PanelAuth: Send + Sync {
    /// Identify the person behind this request, or redirect them to sign in.
    fn authenticate(&self, req: &Request) -> Result<PanelIdentity, AuthChallenge>;
}

pub struct PanelIdentity {
    pub external_id: String,
    pub display_name: String,
    pub status: AccountStatus,
    /// Roles from the identity provider, used for the admin views.
    pub roles: Vec<String>,
}
```

Two implementations to start with.

**`LocalPassword`.** Argon2id, a `panel_users` table, email optional. What a
deployment with no forum runs. This is the only place in the entire system where
a real password with a real work factor exists, which is worth noting because
every other digest in this document is a bearer token by necessity.

**`SmfSso`.** Described below.

### What the panel does beyond credentials

Once it exists, it is the natural home for everything the protocol has no packet
for:

- Profile management. Viewing and renaming game profiles, which is otherwise only
  possible at `0x3020` and `0x3030` in game.
- Match history and statistics, which the protocol exposes only in fragments.
- Friend and group management when `Authority` says an external system owns them,
  which is where the refusal messages point.
- Ban appeals, or at least seeing that you are banned and why. Right now a banned
  player sees a login failure with no explanation.
- Operator views: who is online, what rooms exist, recent matches, credential
  revocation for abuse.

None of that is on the critical path, but the panel is where it goes, and knowing
that keeps it out of the packet handlers.

### `pes-panel` and the HTTP contract

Two crates.

**`pes-panel`** is the web application: the credential schemes, the forms, the
session handling and the `PanelAuth` implementations. It talks to the game
server's data through the contract below rather than through the same process, so
a deployment can run it on a different host from the game server.

**The contract** stays as previously specified, and remains HTTP and JSON so a
forum operator can implement it in PHP inside their forum without writing Rust.
The endpoints:

| Method | Path | Purpose |
|---|---|---|
| `POST` | `/v1/accounts` | Create an account from an external identity |
| `GET` | `/v1/accounts/{id}` | State, status, external id |
| `GET` | `/v1/accounts/{id}/credentials` | List, with name, title, created, last used |
| `POST` | `/v1/accounts/{id}/credentials` | Attach a derived credential for one title |
| `DELETE` | `/v1/credentials/{id}` | Revoke |
| `POST` | `/v1/accounts/{id}/ban` | Ban with a reason |
| `POST` | `/v1/accounts/{id}/unban` | |
| `GET` | `/v1/resolve/{scheme}/{hash}` | What `IdentityProvider` calls on the login path |
| `GET` | `/v1/accounts/{id}/snapshot` | Friends, blocks, groups, inbox headers, in one call |
| `GET` | `/v1/deltas?since={cursor}` | External changes since a cursor |
| `POST` | `/v1/events` | Batch of community events, idempotent by `seq` |

Three properties belong in the spec rather than left to implementers. `POST
/v1/events` is idempotent by sequence number, matching `Storage::apply`, so retry
after a network failure is safe. `GET /v1/deltas` is cursor-based rather than
timestamp-based, because timestamps lose events that land in the same tick and
clock skew between two hosts is real. `GET /v1/accounts/{id}/snapshot` is one call
rather than five, because it sits on the login path.

`/v1/resolve` gains a scheme segment compared to the earlier draft. A digest is
only meaningful within its title's derivation, and two titles could in principle
produce the same 16 bytes from different inputs. Qualifying the lookup costs
nothing and removes the question.

**`pes-community-ref`** is the reference implementation of the contract, backed by
the same SQLite store, so a single-binary deployment works with no forum and the
SMF bridge has something to be checked against.

**`pes-community-http`** is the client: the `IdentityProvider` and
`CommunitySource` that speak the contract, composing with the existing
`CachingIdentity` and `ChainIdentity` so a forum outage does not lock out
everyone who logged in recently.

## 7. SMF

With the panel in place, SMF is two separate integrations that can be adopted
independently. Getting this apart matters, because one of them is a weekend and
the other is not.

### 7a. Panel login via SMF, the small one

The panel is guarded by SMF, and panel users are SMF members. Nothing else
changes: the credential schemes, the forms, the generation and the storage all
stay in the Rust panel.

**Do not validate SMF sessions from outside SMF.** Reading its session store or
reimplementing its cookie format is fragile, differs between 1.x and 2.x, and
breaks on forum upgrades at the worst possible time.

Use a signed redirect instead.

```
player clicks "Game credentials" on the forum
        |
        v
  SMF mod page  (runs inside SMF, so $context['user'] is already there)
        |  builds payload: member id, name, groups, ban state, nonce, expiry
        |  signs it: HMAC-SHA256 with a shared secret
        v
  302 to  https://panel/sso/smf?payload=<base64>&sig=<hex>
        |
        v
   pes-panel verifies signature, expiry and nonce, opens a panel session
```

The SMF side is a single PHP file, on the order of fifty lines. It needs no
database access beyond what SMF already hands it, no schema knowledge, and no
password handling. It survives forum upgrades because it uses SMF's own public
context rather than its internals.

The panel side is a `PanelAuth` implementation that verifies an HMAC, checks
expiry and replay, and maps the payload to a `PanelIdentity`. Roles come across
in the payload, so an SMF admin group can map to panel operator views without the
panel knowing anything about SMF.

Four details that decide whether this is safe:

1. **Bind the nonce to a single use and a short expiry**, sixty seconds is plenty.
   A signed payload that stays valid is a replayable login.
2. **Sign the whole payload including expiry**, not just the member id.
3. **Carry ban state across.** A member banned on the forum should not be able to
   generate a new game credential, and the panel should say why.
4. **Include the forum's canonical member id, never the display name.** Names
   change; the binding must not.

This shape also generalizes. The same `PanelAuth` seam takes an OpenID Connect
implementation later without touching anything above it, which covers Discord,
which is where a lot of these communities actually live.

### 7b. Community data from SMF, the larger one

Syncing friends, blocks, groups and messages, per section 5's `CommunitySource`
and `Authority`. Independent of 7a, and a deployment can adopt 7a alone and keep
all community state local. That is probably the right first configuration.

The mapping, from SMF's schema:

| Contract concept | SMF |
|---|---|
| Account | `smf_members.id_member` |
| Display name | `smf_members.real_name` |
| Ban | `smf_ban_items` and `smf_ban_groups`, or a member group |
| Friends | `smf_members.buddy_list`, a comma-separated list of member ids |
| Blocks | `smf_members.pm_ignore_list` |
| Groups | `smf_membergroups` plus `id_group` and `additional_groups` |
| Messages | `smf_personal_messages` and `smf_pm_recipients` |

**This mapping is from memory and has not been checked against a live install.**
Verify against a real SMF 2.1 database before writing code. Column names changed
between 1.x and 2.x, and `buddy_list` being a comma-separated string in a member
row rather than a join table is exactly the kind of detail worth confirming rather
than assuming.

Three notes on it.

**SMF buddy lists are one-directional.** A member adds a buddy without the buddy
agreeing, while the game protocol has separate request, accept and decline
packets. The honest mapping treats an SMF buddy as a one-way follow and shows as
friends only the pairs where both sides list each other, with in-game requests
disabled and `Authority::External` pointing at the forum's buddy page.

**Membergroups are a poor fit for in-game clubs.** Forum groups are permission
sets; in-game groups are player clubs with leadership, invitations and ban lists.
Friends and identity from the forum with groups owned locally is the better
configuration, which `Authority` per domain already allows.

**Personal messages are personal data.** The in-game inbox at `0x4780` needs
message bodies, so a bridge that mirrors PMs copies private correspondence into a
second system. Keep the in-game inbox local and separate from forum PMs. That is
simpler and less likely to surprise anyone.

## 8. What the player experiences

Worth writing down, because the design should be judged on this rather than on
the diagram.

**With SMF:**

1. Register on the forum as normal. There is no separate game account.
2. Click "Game credentials" in the forum menu. SMF signs them into the panel.
3. Confirm their game username, derived from their forum name, once per account.
4. Pick their title. Click generate. The panel shows a serial and a password,
   once, with a copy button, alongside the username they just confirmed.
5. Enter those three in the game.
6. Create a profile in game, which is `0x3020` and the only account-shaped
   operation the protocol actually has.
7. If they get a new machine, generate a second credential named for it. Same
   username, new serial and password, and revoking one does not touch the other.
8. Friends and groups behave according to what the operator configured, and
   in-game actions the forum owns are refused with a message saying where to do
   them instead.

**Without a forum:** identical, except step 1 is the panel's own sign-up and step
2 is a normal login.

The awkward step in the previous version of this design was making the player
invent a username and password in two places and hope they matched. Generating
the secrets removes it, and keeping the username theirs means the one field they
have to remember is the one they already know. The operator can revoke a single
machine without touching the rest, and still sees one recognizable name behind
all of them.

## 9. Seams for the parts we skip

Standing rule for this project: when a chunk of a server is deliberately not
implemented, leave a seam rather than an absence. A seam is a named extension
point with a default that behaves correctly, so the missing piece can be plugged
in later without reshaping anything around it. An absence is a hole that
everything downstream quietly assumes away, and closing it later means changing
code that was written not knowing it existed.

The distinction is concrete. An absence is a match arm that falls through to
`None`. A seam is a match arm that produces `Unhandled(id)`, which is counted,
logged and answered with the refusal the protocol defines.

This document defers several things. Each gets a seam.

| Deferred | Seam | Default behavior |
|---|---|---|
| Groups, `0x5020`-`0x50f2` | `Domain::Groups` exists in the enum from day one; `Authority` is consulted before every group command | `Authority::External { manage_url: None }`, so group commands are refused on their own reply packet rather than hanging the client |
| Inbox, `0x4780` | `Domain::Messages`, same shape | Empty list response, which is a valid response the client handles |
| Message bodies | `MessageStore` trait with a headers-only default | Headers render, bodies fetch as empty |
| SMF bridge | The HTTP contract is the seam. Nothing in the game server knows SMF exists | `pes-community-ref` is the default implementation |
| Roster hash checking | `RosterPolicy` trait consulted at match start | `AcceptAll` |
| Friend request semantics | `Authority` per domain | Local, mutual requests. An SMF deployment flips it to External |
| Titles not yet reverse engineered | `CredentialScheme` registry | An unregistered title shows no panel card, rather than a broken form |
| Panel identity providers | `PanelAuth` | `LocalPassword`. SMF and OIDC are added implementations, not rewrites |

The seam that matters most is not in this table, because it applies to every
phase rather than to this one.

### Every unhandled packet id is a seam, not a silent drop

`Pes6Profile::parse` currently ends with `_ => None`. A packet id we have not
implemented vanishes with no record, and the client waits forever for a reply
that is never coming. That is the worst failure mode this protocol has, because
it looks identical to a network problem.

Replace it with an explicit unhandled path that:

1. **Counts** the id, so `/metrics` or a log line at shutdown reports exactly
   which packets a real client sent that we ignored.
2. **Logs** it once per id per process, with the id, the body length, and the
   first bytes, so the corpus tooling has something to work from.
3. **Answers** it where the reply id is derivable. Section 1 of
   `docs/coverage.md` establishes that replies sit at request `+1` or `+2`,
   so an unimplemented handler can send a well-formed refusal on the right
   packet rather than nothing at all. A client that gets a refusal shows an
   error. A client that gets silence hangs.

This is worth doing before phase A rather than after, because it turns the first
connection from a real client into a coverage report. Right now we would learn
nothing from it.

The same applies at the title level. A connection arriving on a port whose title
we do not serve should be refused with a log line naming the port, not dropped.

## 10. Build order (design record, not followed as written)

This slots into `docs/coverage.md` phase F, with several pieces pulled
earlier because other work depends on them.

| Step | Item | When |
|---|---|---|
| 1 | Account-scoped social model in `pes-world`, with profile expansion at render time | Before any social handler |
| 2 | Community events on `Event`, and projector fan-out to several sinks | Before any social handler |
| 3 | `CredentialScheme` trait, with the PES6 implementation | With phase B |
| 4 | `pes-panel` with `LocalPassword` auth, game-username derivation and confirmation, credential generation and revocation | With phase B, since profile creation needs an account to exist |
| 5 | `pes-community-ref` provisioning endpoints behind the panel | With phase B |
| 6 | `pes-community-http` identity implementation | With phase B |
| 7 | `SmfSso` panel auth and the SMF PHP redirect shim | Any time after 4. Small and independent |
| 8 | Friends and blocks handlers, `0x4504`-`0x4522`, `0x4580` | Phase F |
| 9 | `CommunitySource` and the `Authority` refusal path | Phase F, with the handlers |
| 10 | Groups, `0x5020`-`0x50f2` | Phase F |
| 11 | Inbox, `0x4780` | Phase F |
| 12 | PES5 `CredentialScheme` | With phase G |
| 13 | PES 2010-2013 `CredentialScheme` and the `/gameid_auth` HTTP endpoint | With phase H |
| 14 | SMF community sync, in PHP against the published contract | After the contract is stable |
| 15 | Roster hash checking | Match phase, unrelated to this document but recorded here |

Steps 1 and 2 are the ones with real design risk. Retrofitting an account-scoped
graph after writing profile-scoped handlers, or adding a second projector sink
after the projector assumes one, are both expensive. Do them first even though
nothing visible works at the end of them.

Step 7 is worth doing early despite sitting low in the dependency order. It is
the piece the operator actually wants, it is roughly fifty lines of PHP plus an
HMAC check, and having it working shapes how the rest of the panel is built.

Step 13 is where the panel and the game server stop being separable for PES
2010-2013, because that client authenticates over HTTP against the same web
service the panel runs on. Worth knowing before designing the deployment, since
it means the panel is not optional for those titles the way it is for PES6.

## 11. What would make this wrong (design record)

- **If the SMF schema mapping is wrong**, section 7 changes and the bridge gets
  harder. Verify before building.
- **If friend lists turn out to be much larger than 50 entries** in practice, the
  online-scoped read model still holds but the login snapshot gets expensive and
  needs pagination.
- **If an operator wants the forum to own everything including groups**, the
  `Authority::External` path has to be good enough that the game is still
  pleasant to use, which means the refusal messages matter more than they look.
- **If a future title has in-protocol registration**, the out-of-band assumption
  breaks for that title. Nothing in the PES 2010-2013 flow suggests it does, but
  PES 2021 with Konami IDs and Steam might, and that is a phase I question.
- **If PES6 clients reject a generated serial**, the generated-credential default
  fails for that title and falls back to player-chosen. The serial is 20
  characters of `[A-Z0-9]` and its format is all that is known, but whether
  the game client itself checks a checksum in the serial it was installed with is
  unconfirmed. Test this before committing to generation as the default, because
  it is cheap to test and the whole panel flow reads differently if it fails.
- **If the PES6 client validates a serial checksum**, the panel cannot generate
  serials, which also kills the not-storing-it change and puts the password back
  in the load-bearing position. That single test decides two things, so run it
  first.
- **If the game does not remember the password between launches**, the generated
  default is wrong and the panel should ask the player to choose one instead,
  still distinct from their forum password. Five minutes with a real client
  settles it, and it should be settled before the panel is built.
- **If two forum members normalize to the same game username**, the panel has to
  ask rather than resolve it silently, and on a large forum that will happen more
  often than it looks. Reserve the normalized form at account creation rather
  than at first credential, so the collision surfaces once and early.
- **If SMF's SSO shim has to touch forum internals** rather than the public
  context it is handed, section 7a stops being fifty lines and stops surviving
  forum upgrades. Verify against a real install early.
