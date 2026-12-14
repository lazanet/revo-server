//! Domain types.
//!
//! Nothing here refers to packets, byte offsets or framing. That is the discipline
//! that lets one World serve several titles: the title profile renders these into
//! wire form, and the World never learns how.

use crate::ids::{LobbyId, ProfileId, RoomId, UserId};

/// A player name, as long as the widest title sends one.
///
/// PES6 sends 48 bytes on profile creation (READ, sender `0xb76b80`); PES5's
/// field is 16. The World keeps the whole name and each title cuts it to its
/// own field when rendering.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Name(String);

impl Name {
    pub const MAX_LEN: usize = 48;

    /// Truncates at the protocol limit rather than rejecting, because a name that
    /// arrives over-length should not drop a login.
    pub fn new(s: impl Into<String>) -> Self {
        let mut s: String = s.into();
        if s.len() > Self::MAX_LEN {
            // Truncate on a char boundary so the result stays valid UTF-8.
            let mut end = Self::MAX_LEN;
            while end > 0 && !s.is_char_boundary(end) {
                end -= 1;
            }
            s.truncate(end);
        }
        Self(s)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// An authenticated account, as resolved by an `IdentityProvider`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: UserId,
    pub display_name: Name,
    /// Provider-scoped identifier, such as an SMF member id. `None` for local accounts.
    pub external_id: Option<String>,
    /// Whether this account's match traffic goes through the server.
    ///
    /// Carried on the account rather than looked up per match, because it is a
    /// property of one player's network and does not change between matches.
    pub relay: RelayPolicy,
}

/// A player profile with its visible statistics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub id: ProfileId,
    pub user: UserId,
    /// Which of the account's fixed slots this occupies.
    ///
    /// Profiles are slots rather than a list: an account always has
    /// [`PROFILE_SLOTS`] of them, creation names one and deletion clears one.
    /// That is why the wire response is a fixed length regardless of how many
    /// are in use, and why a create request carries an index rather than
    /// appending.
    pub slot: u8,
    pub name: Name,
    pub points: u32,
    pub rating: u16,
    pub disconnects: u16,
    /// Total time played, in seconds.
    pub play_seconds: u32,
    /// Matches played. Reported to clients alongside points.
    pub games: u16,
    /// Free text the player sets with `0x4110`, shown on their profile.
    pub comment: String,
    /// The player this profile has picked as its favourite.
    ///
    /// An identifier into the game's own player database, which the server never
    /// resolves. It is stored and handed back, the way `comment` is.
    pub favourite_player: i32,
    /// The team this profile has picked as its favourite: PES5's `0x4110`, a
    /// team id into the game's own database, shown in its profile detail.
    pub favourite_team: u16,
    /// PES 2009's profile card, as the client last sent it on `0x4120`:
    /// favourite team, favourite player, location and the fields around them,
    /// opaque. Empty until the client sends one. Stored and handed back in the
    /// profile detail, the way `comment` is.
    pub card: Vec<u8>,
    /// Place among every player with a record, by fixed-binary points then
    /// play time, sharing a place on a tie; zero without a record. Filled for
    /// a profile detail.
    pub rank: u32,
    /// The teams this profile played its last five matches with, newest
    /// first. Filled for a profile detail.
    pub recent_teams: Vec<u16>,
    /// The client's own settings blobs, as it uploaded them.
    ///
    /// Two of them, opaque. The client compresses and uploads its controller and
    /// game settings so they follow the player between machines, and the server's
    /// whole role is to give back exactly what it was given. Nothing here reads
    /// them, which is why the type says `Vec<u8>` and not anything structured.
    ///
    /// Both must be present before the client is told settings exist; the
    /// recorded session checks for exactly that, because half a settings set would be
    /// applied over the other half of the player's current one.
    pub settings: [Option<Vec<u8>>; SETTINGS_SLOTS],
    /// Every match this profile has finished on this server, counted. The
    /// World fills it from [`crate::records::Records`] whenever it hands a
    /// profile out, so a reader never has to join the two.
    pub stats: crate::records::PlayerStats,
    /// The group this profile's account is in or has applied to. The World
    /// fills it whenever group membership changes, so every record rendered
    /// from a connected profile carries it.
    pub group: Option<ProfileGroup>,
    /// Cup medals, counted over finished cups. See [`crate::cup`].
    pub medals: crate::cup::Medals,
    /// Competitions entered, won and reached the playoff of, on this
    /// profile's title. The World fills it with the medals.
    pub competitions: crate::competition::CompetitionCounts,
}

/// A profile's group as a lobby record shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileGroup {
    pub id: crate::ids::GroupId,
    pub name: String,
    pub role: crate::groups::GroupRole,
}

/// What a player asked for when they started a quick match search.
///
/// The request carries three bytes (inferred): byte 0 is the match length in
/// minutes (`0x0a` for ten, `0x05` for five), byte 1 selects an opponent of
/// similar rating when non-zero, byte 2 allows chat during the match when
/// non-zero. There is no second reading to check that against.
///
/// `minutes` is carried as the byte the client sent rather than as a duration,
/// because the set of values it can take is not known and an unexpected one
/// should reach a log rather than be rounded into a neighbour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct QuickMatchCriteria {
    pub minutes: u8,
    pub similar_rating: bool,
    pub chat: bool,
    /// Which kind of match the search is for, where a title's search names
    /// one (PES 2017 and 2021's `matching_type`: Quick Match, myClub,
    /// Divisions and more search through one command). Two searches pair
    /// only on the same mode. Zero where the title's search has none.
    pub mode: u32,
    /// The mode's matches leave records alone: kept in match history, but
    /// counting toward no rating, table or ranking. PES 2017's own menu says
    /// so of its Quick Match ("Play an online match that won't affect your
    /// overall records", observed 2026-09-30).
    pub unranked: bool,
}

/// The mode bit a title sets on a search made with local guest players. It
/// keeps such searches apart from one-player ones: a 2 vs 2 search must not
/// pair with a 1 vs 1 search.
pub const GUEST_SEARCH: u32 = 0x0001_0000;

/// The mode bit a title sets on a search for four consoles at once, each
/// with one player (PES 2011's Ranking Match 2 vs 2 sends `player_num` 4). The
/// room it opens is held for [`FOUR_PLAYER_SEATS`] searchers, and it pairs
/// only with other searches carrying the bit.
pub const FOUR_PLAYER_SEARCH: u32 = 0x0002_0000;

/// Searchers a [`FOUR_PLAYER_SEARCH`] room is held for.
pub const FOUR_PLAYER_SEATS: usize = 4;

impl QuickMatchCriteria {
    /// How many searchers the pairing this search opens is held for: four
    /// for a [`FOUR_PLAYER_SEARCH`], otherwise two.
    pub fn seats(&self) -> usize {
        if self.mode & FOUR_PLAYER_SEARCH != 0 {
            FOUR_PLAYER_SEATS
        } else {
            crate::world::QUICK_MATCH_SEATS
        }
    }

    /// Decode the three request bytes.
    pub fn from_bytes(b: [u8; 3]) -> Self {
        Self {
            minutes: b[0],
            similar_rating: b[1] != 0,
            chat: b[2] != 0,
            mode: 0,
            unranked: false,
        }
    }

    pub fn to_bytes(self) -> [u8; 3] {
        [self.minutes, self.similar_rating as u8, self.chat as u8]
    }
}

/// One row of a friends list.
///
/// Friends and blocked players come back in one list, because the recorded session
/// keeps both in a single table with a flag and returns them together. The flag
/// rides in the record, so a client can show them differently.
///
/// Profile-scoped even though the graph is account-scoped: this is the expansion
/// that happens at render time. See [`crate::social`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocialEntry {
    pub profile: ProfileId,
    pub name: Name,
    /// Blocked rather than befriended.
    pub blocked: bool,
    /// Whether this player is connected right now.
    ///
    /// Not on PES6's wire, whose row carries only an id and a name; PES5's
    /// `0x4582` row says it (READ, see `location`).
    pub online: bool,
    /// Where the player is, when online: the lobby's name and, when seated,
    /// the room's. PES5's `0x4582` row carries both (READ, parser
    /// `0x83b6f0`, display copy `0x4a6f90`).
    pub location: Option<PlayerLocation>,
}

/// Where an online player is: a lobby, and a room in it when seated.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlayerLocation {
    pub lobby: String,
    /// The lobby's position in its title's lobby list, from zero: what a
    /// fixed-binary client selects it by.
    pub lobby_index: u8,
    pub room: Option<String>,
    /// The room's id, zero when not seated.
    pub room_id: i32,
    /// Whether the room's match is under way: kicked off and not yet over
    /// (`MatchPhase::Playing`).
    pub in_match: bool,
}

/// One player a search found, and where they are if online.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub profile: Profile,
    pub location: Option<PlayerLocation>,
}

/// One row of a group list.
///
/// A group id and a name, which is all a group-list row carries (inferred). Groups are already account-agnostic, so unlike a friends list there
/// is no expansion here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupSummary {
    pub id: crate::ids::GroupId,
    pub name: String,
}

/// One row of a group member or applicant list.
///
/// Profile-scoped, like a friends list, because the wire is. The role byte is
/// in the record (inferred); see
/// [`crate::groups::GroupRole`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupMember {
    pub profile: ProfileId,
    pub name: Name,
    pub role: crate::groups::GroupRole,
    /// Division, from the profile's points.
    pub division: u8,
    pub rating: u16,
    /// Which lobby they are in, or `None` if they are not in one.
    ///
    /// The recorded session writes `0xff` for absent and a lobby index otherwise, so
    /// this is an option rather than a sentinel in the domain.
    pub lobby: Option<u8>,
    pub lobby_name: String,
}

/// One group with the parts its info record needs that the group itself lacks.
///
/// The record carries the leader's profile id and name and the current member
/// count. The group knows its leader as an account and does not count its own
/// members, so both are resolved by the World and travel with it rather than
/// being looked up at render time, where there is nothing to look them up in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupDetail {
    pub group: crate::groups::Group,
    /// `None` if the leader has never been seen on this shard.
    pub leader: Option<GroupMember>,
    pub members: u8,
}

/// One group with everything a title's group screens show about it.
///
/// A superset of [`GroupDetail`]: the member rows themselves rather than their
/// count, and which of them are connected, which the World knows and a
/// renderer cannot find out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupRecord {
    pub group: crate::groups::Group,
    /// `None` if the leader has never been seen on this shard.
    pub leader: Option<GroupMember>,
    /// Leader first, as [`crate::groups::Groups::members`] orders them.
    pub members: Vec<GroupMember>,
    /// Which of `members` have a connection right now.
    pub online: Vec<crate::ids::ProfileId>,
    /// The members' match records added together, for a title whose group
    /// screens show a group's results. CHOSEN: no match is recorded for a
    /// group as such, so a group's record is what its members have played.
    pub stats: crate::records::PlayerStats,
}

/// One application or invitation, as a list of them shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupRequestRow {
    pub kind: crate::groups::GroupRequestKind,
    /// The player on the other side, whose id a follow-up names: the applicant
    /// of an application to the asker's group, the leader of the group behind
    /// an invitation to the asker, the leader of the group the asker applied
    /// to, or the player the asker's group invited.
    pub profile: crate::ids::ProfileId,
    pub name: Name,
    pub group: crate::ids::GroupId,
    pub group_name: String,
    /// When it was made, in seconds since the Unix epoch; 0 if not recorded.
    pub at: i64,
}

/// A stored message.
///
/// The type exists so the empty list
/// is an empty list of something rather than an unconditional pair of markers,
/// which is what makes adding a real inbox a matter of filling it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxMessage {
    pub from: ProfileId,
    pub from_name: Name,
    pub subject: String,
    pub body: String,
    /// Seconds since the Unix epoch.
    pub sent_at: u64,
    pub read: bool,
}

/// What a player says about themselves on the card other players see.
///
/// Three free texts, because that is what the key-value era's
/// `CMD_SET_PLAYERPROFILE` sends (`favorite_team`, `favorite_player`, `intro`)
/// and what `CMD_GET_PLAYERINFO` hands back to anyone who looks
/// (`favoriteTeam`, `favoritePlayer`, `intro`). Held as text even where a title
/// sends a team or player id, so one store serves every title.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PublicProfile {
    pub favourite_team: String,
    pub favourite_player: String,
    pub intro: String,
}

/// One row of a follow list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowEntry {
    pub profile: ProfileId,
    pub name: Name,
    /// The flag `CMD_LOCK_FOLLOW_USER` sets.
    pub locked: bool,
    pub online: bool,
}

/// Another player, as one requester sees them.
///
/// Carries what depends on who is asking (`following`) next to what does not,
/// because a title renders the two into one reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerCard {
    pub profile: ProfileId,
    pub name: Name,
    pub public: PublicProfile,
    /// Whether the requester follows this player.
    pub following: bool,
    /// How many accounts follow this player.
    pub followers: u32,
    pub online: bool,
    /// The player's match record. See [`crate::records`].
    pub stats: crate::records::PlayerStats,
}

/// Which of a player's refusal lists an entry is on.
///
/// Two, because PES 2021 keeps two: `CMD_SET_MATCHREJECTPID` for opponents it
/// will not face, which PES 2013 and PES 2017 have too, and
/// `CMD_SET_COOP_REJECT` for players it will not team up with. Each has its own
/// list command, so they are kept apart.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum RejectList {
    /// Not to be matched against.
    Match,
    /// Not to be teamed with in co-op.
    Coop,
}

/// Which side of a mailbox a mail is looked at from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MailFolder {
    /// Mail this player received.
    Inbox,
    /// Mail this player sent.
    Sent,
}

/// A short mail between two players.
///
/// Profile-scoped at both ends, because the key-value era addresses one by
/// `to_pid` and lists it with `to_name` (PES 2013's `smlist`, read from the
/// client). Each end deletes its own copy; the mail is gone when both have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mail {
    pub id: crate::ids::MailId,
    pub from: ProfileId,
    pub from_name: Name,
    pub to: ProfileId,
    pub to_name: Name,
    pub subject: String,
    pub body: String,
    /// Seconds since the Unix epoch, stamped by the connection that sent it.
    pub sent_at: u64,
    /// Whether the recipient has opened it (`Command::ReadMail` on the
    /// inbox).
    pub read: bool,
}

/// Whether two searchers should be put in the same room.
///
/// A seam, because matchmaking is a product decision and no known policy
/// exists to copy, so this exists to be replaced rather than to be
/// the last word.
///
/// The World calls this and nothing else to decide a pairing, so a deployment
/// that wants rating bands, regional preference or a queue that widens over time
/// implements this and changes nothing else.
pub trait Matchmaker: std::fmt::Debug + Send + Sync {
    /// Whether `candidate` may join the room `waiting` is holding.
    ///
    /// Both profiles are passed so a policy can use rating, division or games
    /// played. The World has already established that both are in the same lobby
    /// and that the room has space.
    fn accepts(
        &self,
        waiting: &Profile,
        waiting_criteria: QuickMatchCriteria,
        candidate: &Profile,
        candidate_criteria: QuickMatchCriteria,
    ) -> bool;
}

/// Rating gap two players will accept when either asked for a similar opponent.
///
/// Chosen, not observed. No captured implementation matches on rating at all, so
/// there is nothing to copy and this is a starting value rather than a finding.
pub const DEFAULT_RATING_BAND: u16 = 200;

/// The default policy: same match length, and a rating band if either asked.
///
/// Deliberately simple. It pairs on the one criterion both players stated
/// explicitly, honours the similar-rating flag when either side set it, and
/// ignores the chat flag, which is a preference about the match rather than about
/// the opponent.
#[derive(Debug, Clone, Copy)]
pub struct SameLengthMatchmaker {
    pub rating_band: u16,
}

impl Default for SameLengthMatchmaker {
    fn default() -> Self {
        Self {
            rating_band: DEFAULT_RATING_BAND,
        }
    }
}

impl Matchmaker for SameLengthMatchmaker {
    fn accepts(
        &self,
        waiting: &Profile,
        waiting_criteria: QuickMatchCriteria,
        candidate: &Profile,
        candidate_criteria: QuickMatchCriteria,
    ) -> bool {
        if waiting_criteria.minutes != candidate_criteria.minutes {
            return false;
        }
        // Either player asking for a similar opponent binds both. Honouring it
        // only for the one who asked would put the other in a match they did not
        // ask for, which is the case the flag exists to prevent.
        if waiting_criteria.similar_rating || candidate_criteria.similar_rating {
            // A profile with no rating yet is compared at the rating its first
            // match will start from, or a new player could never meet anyone
            // who has played.
            let rated = |p: &Profile| {
                if p.rating == 0 {
                    crate::standings::START_RATING.min(u32::from(u16::MAX)) as u16
                } else {
                    p.rating
                }
            };
            return rated(waiting).abs_diff(rated(candidate)) <= self.rating_band;
        }
        true
    }
}

/// A policy that pairs anyone with anyone.
///
/// Useful on a server with few players, where a strict policy means nobody ever
/// matches, and in tests that are about the queue rather than about the policy.
#[derive(Debug, Clone, Copy, Default)]
pub struct AnyOpponentMatchmaker;

impl Matchmaker for AnyOpponentMatchmaker {
    fn accepts(
        &self,
        _: &Profile,
        _: QuickMatchCriteria,
        _: &Profile,
        _: QuickMatchCriteria,
    ) -> bool {
        true
    }
}

/// Profile slots an account holds.
///
/// Three in every title of this family. The recorded session always returns this
/// many records, padding unused slots with zeros, so the response is a fixed
/// length regardless of how many exist.
pub const PROFILE_SLOTS: usize = 3;

impl Profile {
    /// Competitive division, derived from points.
    ///
    /// Thresholds observed in the recorded session: divisions 0 through 4, with
    /// boundaries at 250, 450, 600 and 750 points.
    pub fn division(&self) -> u8 {
        division_of(self.points)
    }

    /// The points a PES5/PES6 client is shown: the record's
    /// [`crate::records::PlayerStats::fixed_points`] once there is a record,
    /// and the stored points before, which is what a profile imported
    /// from elsewhere has.
    pub fn fixed_points(&self) -> u32 {
        if self.stats.won + self.stats.drawn + self.stats.lost == 0 {
            self.points
        } else {
            self.stats.fixed_points()
        }
    }

    /// The division [`Self::fixed_points`] falls in.
    pub fn fixed_division(&self) -> u8 {
        if self.stats.won + self.stats.drawn + self.stats.lost == 0 {
            if crate::records::scoring().division == crate::records::DivisionBasis::Quintiles {
                0
            } else {
                division_of(self.points)
            }
        } else {
            self.stats.fixed_division()
        }
    }
}

/// The division a points total falls in: thresholds 250, 450, 600 and 750
/// (observed, a captured PES6 server).
pub fn division_of(points: u32) -> u8 {
    const THRESHOLDS: [u32; 4] = [250, 450, 600, 750];
    THRESHOLDS.iter().position(|t| points < *t).unwrap_or(4) as u8
}

impl Profile {
    pub fn new(id: ProfileId, user: UserId, name: Name) -> Self {
        Self {
            id,
            user,
            slot: 0,
            name,
            points: 0,
            rating: 0,
            disconnects: 0,
            play_seconds: 0,
            games: 0,
            comment: String::new(),
            favourite_player: 0,
            favourite_team: 0,
            card: Vec::new(),
            rank: 0,
            recent_teams: Vec::new(),
            settings: [None, None],
            stats: Default::default(),
            group: None,
            medals: Default::default(),
            competitions: Default::default(),
        }
    }
}

/// Whether an account's matches are relayed or played directly.
///
/// Every title in this family plays peer to peer: the server hands each player
/// the other's address and they connect directly. Behind carrier-grade NAT that
/// usually fails, because the carrier's own NAT will not hold the mapping a hole
/// punch needs and the player has no router to forward a port on.
///
/// A relayed account is handed the server's address instead, and the server
/// forwards the bytes. That is TURN, and it is the same fallback ICE uses.
///
/// # Why this is opt-in and per account
///
/// Relaying costs the operator two streams of bandwidth for the length of every
/// match, and adds a hop of latency. Direct play costs a row in a table. So the
/// default is direct for everyone, and an operator turns it on for the players
/// who need it. A player behind carrier-grade NAT is behind it every time, so
/// setting it once is enough.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RelayPolicy {
    /// Connect directly to the other player.
    #[default]
    Direct,
    /// Route this account's match traffic through the server.
    Relayed,
}

impl RelayPolicy {
    pub const fn as_str(self) -> &'static str {
        match self {
            RelayPolicy::Direct => "direct",
            RelayPolicy::Relayed => "relayed",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "direct" => Some(RelayPolicy::Direct),
            "relayed" => Some(RelayPolicy::Relayed),
            _ => None,
        }
    }

    /// Whether a match between these participants has to be relayed.
    ///
    /// **Any one participant is enough.** If either end cannot be reached
    /// directly then the pair cannot connect directly, whatever the other end's
    /// network looks like, so the decision is an "or" and not an "and". Getting
    /// this backwards would leave exactly the players this feature exists for
    /// still unable to play.
    pub fn match_is_relayed(participants: impl IntoIterator<Item = RelayPolicy>) -> bool {
        participants.into_iter().any(|p| p == RelayPolicy::Relayed)
    }
}

impl std::fmt::Display for RelayPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The addresses a client reports for peer-to-peer connection.
///
/// Clients report two, conventionally a LAN and a WAN address. The server treats
/// them as opaque and forwards them unchanged; it never verifies them, and it never
/// carries match traffic itself.
///
/// # The single point where that could change
///
/// Because nothing verifies these, a server could substitute its own address and
/// relay, turning peer-to-peer into peer-to-server-to-peer. That is what would
/// let two players behind carrier-grade NAT reach each other, and it is TURN
/// rather than anything exotic.
///
/// This type is where it happens: every title's peer introduction, in both eras,
/// passes through here. `pes_runtime::relay` does the substitution, on the way
/// from the World to the dispatcher, for a room whose
/// [`Message::PeerAddresses`](crate::command::Message::PeerAddresses) names a
/// host. It stays off unless a deployment configures a relay and an account opts
/// in, because carrying match traffic inverts the resource model the rest of this
/// server is built on, and because nobody has ever captured PES match traffic, so
/// the relay rests on three unverified assumptions about the payload. See
/// `docs/coverage.md` section 9b.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PeerAddresses {
    pub primary: SocketAddrPair,
    pub secondary: SocketAddrPair,
    /// The PES 2010-2013 generation's report, which does not fit the two pairs
    /// above: Konami's NTL library reports three addresses and a NAT type. See
    /// [`NtlAddresses`]. `None` for every other title.
    pub ntl: Option<NtlAddresses>,
}

/// What a PES 2010-2013 client reports in `CMD_SEND_IPANDPORT_NTL`, kept as it
/// was sent so it can be handed to another player exactly as it arrived.
///
/// Observed on a retail PES 2013: `ntl_nat_type` a number, and `host_addr`,
/// `reflexive_addr`, `relayed_addr` each `{address_family=1,sa_data="…"}` with
/// `sa_data` fourteen bytes in hex - the port, big-endian, at the front and the
/// IPv4 address four bytes later (`16620000C0A80095…` is port 5730 at
/// 192.168.0.149). The same shape is what the client reads back for each room
/// member in `CMD_REQWATCHL_ROOMPLAYERLIST_NTL`, per its own field table, so
/// nothing here interprets it beyond keeping it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NtlAddresses {
    pub nat_type: i64,
    pub host: String,
    pub reflexive: String,
    pub relayed: String,
}

impl NtlAddresses {
    /// Bit observed in a retail PES 2013 client (`docs/pes2013-ntl-handshake.md`):
    /// its own `AddPeer` (address `0xd161d0`) rejects a peer record outright
    /// unless `nat_type & 0x10` is set. That is the client's own verdict on
    /// whether it can accept a peer at all, read directly out of the code that
    /// enforces it, so it is the strongest signal this project has for "this
    /// report cannot hole-punch."
    const PES2013_ACCEPTS_PEER: i64 = 0x10;

    /// Whether this report is one the reporting client's own NTL library would
    /// refuse to add as a peer, and so a direct connection to it would not be
    /// attempted at all.
    ///
    /// OBSERVED for PES 2013 (see [`Self::PES2013_ACCEPTS_PEER`]). PES 2017 and
    /// PES 2021 report the same `ntl_nat_type` field through the same NTL
    /// library family (`docs/pes2017-ntl.md`, `docs/pes2021-matching-sequence.md`),
    /// so the bit is CHOSEN to carry over pending a read of either client's own
    /// `AddPeer` equivalent; nothing here has confirmed it does.
    pub fn client_would_reject_peer(&self) -> bool {
        self.nat_type & Self::PES2013_ACCEPTS_PEER == 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SocketAddrPair {
    /// Address as reported by the client, kept verbatim.
    pub addr: String,
    pub port: u16,
}

/// Which side of a match a player or goal belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Side {
    Home,
    Away,
}

impl Side {
    /// The opposing side.
    pub fn other(self) -> Self {
        match self {
            Side::Home => Side::Away,
            Side::Away => Side::Home,
        }
    }
}

/// How far a room has progressed towards and through a match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MatchPhase {
    /// No match pending. Players are settling in.
    #[default]
    Idle,
    /// Participants are marking themselves ready.
    Ready,
    /// Captains are choosing teams.
    TeamSelect,
    /// Match under way.
    Playing,
    /// Match over, result recorded.
    Finished,
    /// Some players have left the result screen and others are still on it:
    /// the series is ending (room phase 10, inferred).
    SeriesEnding,
}

/// Scoring periods a match is divided into.
pub const PERIODS: usize = 5;

/// Which period a goal belongs to.
///
/// Goals are recorded per period rather than as a running total, because that is
/// what the wire carries and because a scoreboard needs the breakdown to show
/// extra time and penalties separately.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Period {
    FirstHalf,
    SecondHalf,
    ExtraFirst,
    ExtraSecond,
    Penalties,
}

impl Period {
    /// The later of two periods.
    pub fn max_with(self, other: Period) -> Period {
        if other.index() > self.index() {
            other
        } else {
            self
        }
    }

    pub fn index(self) -> usize {
        match self {
            Period::FirstHalf => 0,
            Period::SecondHalf => 1,
            Period::ExtraFirst => 2,
            Period::ExtraSecond => 3,
            Period::Penalties => 4,
        }
    }

    /// The period a reported match state corresponds to.
    ///
    /// States that are not play, such as half time, keep goals in the period
    /// that just finished rather than inventing a new one.
    pub fn from_match_state(state: u8) -> Self {
        match state {
            0 | 1 => Period::FirstHalf,
            2 | 3 => Period::SecondHalf,
            4 | 5 => Period::ExtraFirst,
            6 | 7 => Period::ExtraSecond,
            _ => Period::Penalties,
        }
    }
}

/// Goals by one side, split by period.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PeriodGoals(pub [u8; PERIODS]);

impl PeriodGoals {
    pub fn total(&self) -> u32 {
        self.0.iter().map(|g| *g as u32).sum()
    }

    pub fn add(&mut self, period: Period) {
        let slot = &mut self.0[period.index()];
        // Saturating because the wire carries one byte per period; a client
        // reporting 256 goals in a half is malfunctioning, not overflowing us.
        *slot = slot.saturating_add(1);
    }
}

/// A match score, as a scoreboard shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Score {
    pub home: u32,
    pub away: u32,
}

/// What a match becomes when a player disconnects in the middle of it. The
/// disconnect counts against the leaver whichever is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case", tag = "record")]
pub enum DisconnectPolicy {
    /// Recorded at the score it had.
    #[default]
    Score,
    /// Not recorded at all (inferred as the usual default).
    Discard,
    /// Recorded as a loss for the leaver at this score (inferred).
    Loss { player: u8, opponent: u8 },
    /// A fixed-binary 1 v 1 is recorded at its score with the leaver charged
    /// only when [`walkout_charged`] says the walkout is suspect; otherwise
    /// it is not recorded and nobody is charged. Anything else as `Score`.
    Arbitrated,
}

/// Whether a player who walks out of a 1 v 1 at `score` after `minutes` of
/// the match clock is charged, under [`DisconnectPolicy::Arbitrated`]: the
/// leading side is the one ahead (away on a draw), and a walkout is suspect
/// when the leader is two or more goals up after kickoff, or at any score
/// from the fifteenth minute; the leader itself is never charged (chosen
/// rule).
pub fn walkout_charged(score: Score, minutes: u8, leaver: Side) -> bool {
    let leading = if score.home > score.away {
        Side::Home
    } else {
        Side::Away
    };
    let (left, right) = match leading {
        Side::Home => (score.home, score.away),
        Side::Away => (score.away, score.home),
    };
    let suspect =
        (left.saturating_sub(1) > right && minutes > 0) || (left >= right && minutes >= 15);
    suspect && leaver != leading
}

/// Lobby type code of a lobby whose matches are not recorded (a captured
/// server's "noStats" lobby).
pub const LOBBY_TYPE_NO_STATS: u8 = 0x20;

/// Settings blobs a fixed-binary client uploads per profile.
pub const SETTINGS_SLOTS: usize = 2;

/// State of the match a room is playing or preparing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MatchState {
    pub phase: MatchPhase,
    pub home: Option<ProfileId>,
    pub away: Option<ProfileId>,
    pub home_team: Option<u16>,
    pub away_team: Option<u16>,
    pub home_goals: PeriodGoals,
    pub away_goals: PeriodGoals,
    /// Match clock as the client reports it. A single byte on the wire.
    pub clock: u8,
    /// Match state as the client last reported it, which determines the period
    /// a goal is recorded against.
    pub state: u8,
    /// Pre-match screens every participant has said ready on since the match
    /// was started, on a title that steps through them
    /// (`pes_proto::TitleSpec::steps_match_setup`): 0 side selection, 1 match
    /// settings, 2 team selection, 3 kit selection, 4 formation, 5 the match
    /// itself. Zero everywhere else.
    pub setup_step: u8,
    /// Players on a side who are not its captain, in a two-a-side match:
    /// the side assignment's slots 2 and 3.
    pub extras: Vec<(ProfileId, Side)>,
    /// Players who left this match before its result while their team played
    /// on. Each is charged a disconnection when the match is recorded, and
    /// none of them decides the winner. Cleared when the sides are reported
    /// again.
    pub walked_out: Vec<ProfileId>,
    /// Every goal reported with who scored it, in order. Empty for a title
    /// whose goal report names no scorer. See [`GoalScored`].
    pub goals_scored: Vec<GoalScored>,
    /// After the result of a match its room's owner started from the room
    /// (`Command::BeginRoomMatch`), the players not yet back from their
    /// post-match screens: back is having left the game and then asked for
    /// the room's addresses or entries. The last one stays named until the
    /// room waits again, a moment after it is back; until then the room is
    /// between its result and its next match. Empty at every other time.
    pub returning: Vec<ProfileId>,
}

/// One goal as a match report named it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GoalScored {
    /// The side the goal counts for.
    pub side: Side,
    pub period: Period,
    /// The match clock when it was reported.
    pub clock: u8,
    /// The player who had the scoring footballer under control, zero for a
    /// footballer nobody controlled.
    pub player: ProfileId,
    /// The footballer who scored plays for the other side.
    pub own_goal: bool,
}

/// The step [`MatchState::setup_step`] reaches when every pre-match screen is
/// done and the match itself is under way.
pub const SETUP_STEPS: u8 = 5;

impl MatchState {
    /// Whether the phase permits score and clock updates.
    pub fn is_playing(&self) -> bool {
        self.phase == MatchPhase::Playing
    }

    /// Running score across every period.
    pub fn score(&self) -> Score {
        Score {
            home: self.home_goals.total(),
            away: self.away_goals.total(),
        }
    }

    /// The period a goal reported now belongs to.
    pub fn current_period(&self) -> Period {
        Period::from_match_state(self.state)
    }

    /// Which side this profile is captain of, if either.
    pub fn side_of(&self, profile: ProfileId) -> Option<Side> {
        if self.home == Some(profile) {
            Some(Side::Home)
        } else if self.away == Some(profile) {
            Some(Side::Away)
        } else {
            self.extras
                .iter()
                .find(|(p, _)| *p == profile)
                .map(|(_, side)| *side)
        }
    }
}

/// Whether a room occupant intends to play or to watch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Participation {
    Playing,
    Spectating,
}

/// A chat message held in a lobby's scrollback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub from: ProfileId,
    pub from_name: Name,
    pub text: String,
    /// The scope and four bytes a fixed-binary chat request carried, which
    /// every delivery of the line echoes. `None` for a line no such request
    /// produced.
    pub echo: Option<[u8; 6]>,
}

/// Summary of a lobby, for the lobby list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LobbySummary {
    pub id: LobbyId,
    pub name: String,
    pub occupants: u16,
    pub capacity: u16,
    /// Opaque type code echoed to clients. See `LobbyConfig::type_code`.
    pub type_code: u8,
}

/// Summary of a room, for the room list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomSummary {
    pub id: RoomId,
    pub name: String,
    pub occupants: u8,
    pub capacity: u8,
    pub password_protected: bool,
}

/// One occupant of a room, with the roles a client needs to render it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoomOccupant {
    pub profile: ProfileId,
    pub is_owner: bool,
    /// Whether this player started the current match.
    pub is_match_starter: bool,
    pub side: Option<Side>,
    pub spectator: bool,
    /// Ordinal within the room, as joined.
    pub position: u8,
    /// Index among the room's participants, or `None` for someone watching.
    ///
    /// Not a boolean: the protocol identifies participants by their slot, so the
    /// first participant is 0 and the second is 1. An earlier reading treated the
    /// absent value as meaning "playing", which was backwards.
    pub participant_slot: Option<u8>,
}

/// Everything a client is told about one room.
///
/// Richer than [`RoomSummary`] because clients are sent the full state of a room
/// on every change, not a listing entry. Kept in domain terms: a title profile
/// decides how it reaches the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomDetail {
    pub id: RoomId,
    pub name: String,
    pub locked: bool,
    pub occupants: Vec<RoomOccupant>,
    pub match_state: MatchState,
    /// Match length in minutes, as the room's owner set it.
    ///
    /// Carried in minutes rather than in the units the wire uses. PES5 sends this
    /// as a single byte counting fifths of an hour, which is a fact about that
    /// encoding and belongs in the layout code, not here.
    pub match_minutes: u8,
    /// See [`crate::command::Command::SetRoomOptions`]. Empty unless set.
    pub client_options: Vec<u8>,
}

/// Match length a newly created room starts with.
///
/// Ten minutes, which is what the recorded session's rooms default to.
pub const DEFAULT_MATCH_MINUTES: u8 = 10;

/// One occupant's address record, as distributed to the rest of a room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerRecord {
    pub profile: ProfileId,
    pub addresses: PeerAddresses,
    /// Index among the room's participants, or `None` for someone watching.
    /// Same encoding as [`RoomOccupant::participant_slot`].
    pub participant_slot: Option<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn division_follows_the_observed_thresholds() {
        let mut p = Profile::new(ProfileId(1), UserId(1), Name::new("x"));
        for (points, expected) in [
            (0, 0),
            (249, 0),
            (250, 1),
            (449, 1),
            (450, 2),
            (599, 2),
            (600, 3),
            (749, 3),
            (750, 4),
            (1234, 4),
        ] {
            p.points = points;
            assert_eq!(p.division(), expected, "points {points}");
        }
    }

    #[test]
    fn name_truncates_at_the_protocol_limit() {
        let n = Name::new("abcdefghijklmnopqrstuvwxyz".repeat(2));
        assert_eq!(n.as_str().len(), Name::MAX_LEN);
    }

    #[test]
    fn name_truncation_respects_char_boundaries() {
        // Thirteen 4-byte characters is 52 bytes; truncating to 48 must not
        // split one.
        let n = Name::new("😀".repeat(13));
        assert!(n.as_str().len() <= Name::MAX_LEN);
        assert_eq!(n.as_str().chars().count(), 12);
    }

    #[test]
    fn short_names_are_untouched() {
        assert_eq!(Name::new("tester").as_str(), "tester");
    }
}
