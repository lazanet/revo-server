//! An operator's edits to a title's lobby list while the server runs.
//!
//! A fixed-binary client names a lobby by its place in the list it was sent
//! (`0x4202`'s lobby byte), and its profile turns that place into an id from
//! the title's first lobby at start (`lobby_at`). So the World keeps each
//! title's first id ([`World::title_base`]) and reads a fixed-binary choice as
//! a place in the title's current list ([`World::listed_lobby`]); the list can
//! then be renamed, reordered, grown and shrunk without the ids the profiles
//! compute going stale. A lobby with anyone in it, or any room, is never
//! removed: the edit keeps it, at the end of the list.

use super::*;

/// One lobby in an edited list. `id` names a lobby the list already has;
/// `None` adds one.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LobbyEdit {
    #[serde(default)]
    pub id: Option<LobbyId>,
    pub name: String,
    pub capacity: u16,
    pub max_rooms: usize,
    /// `None` keeps the lobby's type (an added lobby takes the title's
    /// ordinary type).
    #[serde(default)]
    pub type_code: Option<u8>,
    #[serde(default)]
    pub flags: LobbyFlags,
}

/// One lobby as the panel lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LobbyRow {
    pub title: pes_proto::Title,
    pub id: LobbyId,
    pub name: String,
    pub capacity: u16,
    pub max_rooms: usize,
    pub type_code: u8,
    pub flags: LobbyFlags,
    pub occupants: usize,
    pub rooms: usize,
}

impl World {
    /// Every lobby, in each title's list order, for the panel.
    pub fn lobby_board(&self) -> Vec<LobbyRow> {
        self.lobbies
            .iter()
            .filter(|l| l.group.is_none())
            .map(|l| LobbyRow {
                title: l.config.title,
                id: l.config.id,
                name: l.config.name.clone(),
                capacity: l.config.capacity,
                max_rooms: l.config.max_rooms,
                type_code: l.config.type_code,
                flags: self.lobby_flags(l.config.id),
                occupants: l.occupants.len(),
                rooms: l.rooms.len(),
            })
            .collect()
    }

    /// The lobby a fixed-binary client chose by its place in the list: the
    /// id its profile computed less the title's base is that place. Any
    /// other session's lobby id is the lobby itself.
    pub(super) fn listed_lobby(&self, conn: ConnId, lobby: LobbyId) -> LobbyId {
        let Some(title) = self.sessions.get(&conn).map(|s| s.title) else {
            return lobby;
        };
        if !title.spec().lobby_player_records {
            return lobby;
        }
        let Some(base) = self.title_base.get(&title) else {
            return lobby;
        };
        let Some(place) = lobby.0.checked_sub(base + 1) else {
            return lobby;
        };
        self.lobbies
            .iter()
            .filter(|l| l.config.title == title)
            .nth(usize::from(place))
            .map_or(LobbyId(u16::MAX), |l| l.config.id)
    }

    /// Replace `title`'s lobby list with `edits`. A lobby left out with
    /// anyone or any room in it is kept, at the end. Returns the event that
    /// keeps the list for the next start.
    pub(super) fn on_edit_lobbies(
        &mut self,
        title: pes_proto::Title,
        edits: Vec<LobbyEdit>,
    ) -> Outcome {
        let ordinary = self
            .lobbies
            .iter()
            .find(|l| l.config.title == title)
            .map_or(crate::world::LOBBY_TYPE_DEFAULT, |l| l.config.type_code);
        let mut next_id = self
            .lobbies
            .iter()
            .map(|l| l.config.id.0)
            .max()
            .unwrap_or(0);
        let (mut mine, others): (Vec<Lobby>, Vec<Lobby>) = std::mem::take(&mut self.lobbies)
            .into_iter()
            .partition(|l| l.config.title == title && l.group.is_none());
        self.lobbies = others;
        let mut listed = Vec::new();
        for edit in edits {
            let found = edit
                .id
                .and_then(|id| mine.iter().position(|l| l.config.id == id));
            let mut lobby = match found {
                Some(i) => mine.remove(i),
                None => {
                    next_id += 1;
                    Lobby {
                        config: LobbyConfig {
                            id: LobbyId(next_id),
                            name: String::new(),
                            capacity: 0,
                            max_rooms: 0,
                            type_code: ordinary,
                            title,
                        },
                        occupants: Vec::new(),
                        rooms: Vec::new(),
                        next_room_id: 1,
                        history: Vec::new(),
                        team_searches: Vec::new(),
                        session_rooms: Vec::new(),
                        group: None,
                    }
                }
            };
            lobby.config.name = edit.name;
            lobby.config.capacity = edit.capacity.max(1);
            lobby.config.max_rooms = edit.max_rooms.max(1);
            if let Some(code) = edit.type_code {
                lobby.config.type_code = code;
            }
            self.lobby_flags.insert(lobby.config.id, edit.flags);
            listed.push(lobby);
        }
        // Left out of the list: removed when nobody is in it, kept otherwise.
        for lobby in mine {
            if lobby.occupants.is_empty() && lobby.rooms.is_empty() {
                self.lobby_flags.remove(&lobby.config.id);
            } else {
                listed.push(lobby);
            }
        }
        let saved: Vec<LobbyEdit> = listed
            .iter()
            .map(|l| LobbyEdit {
                id: Some(l.config.id),
                name: l.config.name.clone(),
                capacity: l.config.capacity,
                max_rooms: l.config.max_rooms,
                type_code: Some(l.config.type_code),
                flags: self.lobby_flags(l.config.id),
            })
            .collect();
        self.lobbies.extend(listed);
        Outcome::default().with_event(Event::LobbiesSaved {
            title: title.as_str().to_string(),
            lobbies: saved,
        })
    }
}
