//! What the public stats service shows of the recorded session: every lobby with
//! its players, rooms, recent chat and the matches being played. Names only,
//! never an address or an account.

use super::*;

/// One lobby, as the public stats service shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicLobby {
    pub id: LobbyId,
    pub title: pes_proto::Title,
    pub name: String,
    pub type_code: u8,
    pub flags: LobbyFlags,
    /// Players in the lobby, in a room or not.
    pub users: Vec<(ProfileId, String)>,
    pub rooms: Vec<PublicRoom>,
    /// The last lines of lobby chat, oldest first: when, who, what.
    pub chat: Vec<(i64, String, String)>,
}

/// One room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicRoom {
    pub name: String,
    pub phase: MatchPhase,
    pub owner: String,
    pub players: Vec<String>,
    /// The match being played here, if one is.
    pub game: Option<PublicMatch>,
}

/// A match being played.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicMatch {
    /// When it kicked off, as [`World::now`] read then; zero if unknown.
    pub started_at: i64,
    pub score: (u32, u32),
    pub home_team: Option<u16>,
    pub away_team: Option<u16>,
    /// The match clock and state as the client last reported them.
    pub clock: u8,
    pub state: u8,
    /// Each side's players, captain first.
    pub home: Vec<String>,
    pub away: Vec<String>,
}

/// Lines of lobby chat [`World::public_board`] carries per lobby.
pub const PUBLIC_CHAT_LINES: usize = 10;

impl World {
    /// Every lobby as the public stats service shows it.
    pub fn public_board(&self) -> Vec<PublicLobby> {
        let name_of = |p: ProfileId| -> String {
            self.sessions
                .values()
                .find_map(|s| {
                    s.active_profile()
                        .filter(|q| q.id == p)
                        .map(|q| q.name.as_str().to_string())
                })
                .or_else(|| {
                    self.directory
                        .values()
                        .find(|(id, _)| *id == p)
                        .map(|(_, n)| n.as_str().to_string())
                })
                .unwrap_or_default()
        };
        self.lobbies
            .iter()
            .map(|l| {
                let users = l
                    .occupants
                    .iter()
                    .filter_map(|c| self.profile_of(*c))
                    .map(|p| (p.id, p.name.as_str().to_string()))
                    .collect();
                let rooms = l
                    .rooms
                    .iter()
                    .map(|r| {
                        let owner = r
                            .owner
                            .filter(|o| r.occupants.contains(o))
                            .or_else(|| r.occupants.first().copied())
                            .and_then(|c| self.profile_of(c))
                            .map(|p| p.name.as_str().to_string())
                            .unwrap_or_default();
                        let players = r
                            .occupants
                            .iter()
                            .filter_map(|c| self.profile_of(*c))
                            .map(|p| p.name.as_str().to_string())
                            .collect();
                        let m = &r.match_state;
                        let game = (m.phase == MatchPhase::Playing).then(|| {
                            let side = |captain: Option<ProfileId>, side: Side| {
                                captain
                                    .into_iter()
                                    .chain(
                                        m.extras
                                            .iter()
                                            .filter(|(_, s)| *s == side)
                                            .map(|(p, _)| *p),
                                    )
                                    .map(name_of)
                                    .collect()
                            };
                            let score = m.score();
                            PublicMatch {
                                started_at: r.kicked_off_at,
                                score: (score.home, score.away),
                                home_team: m.home_team,
                                away_team: m.away_team,
                                clock: m.clock,
                                state: m.state,
                                home: side(m.home, Side::Home),
                                away: side(m.away, Side::Away),
                            }
                        });
                        PublicRoom {
                            name: r.name.clone(),
                            phase: m.phase,
                            owner,
                            players,
                            game,
                        }
                    })
                    .collect();
                let public: Vec<_> = l.history.iter().filter(|h| h.between.is_none()).collect();
                let skip = public.len().saturating_sub(PUBLIC_CHAT_LINES);
                let chat = public
                    .into_iter()
                    .skip(skip)
                    .map(|h| {
                        (
                            h.at,
                            h.line.from_name.as_str().to_string(),
                            h.line.text.clone(),
                        )
                    })
                    .collect();
                PublicLobby {
                    id: l.config.id,
                    title: l.config.title,
                    name: l.config.name.clone(),
                    type_code: l.config.type_code,
                    flags: self.lobby_flags(l.config.id),
                    users,
                    rooms,
                    chat,
                }
            })
            .collect()
    }
}
