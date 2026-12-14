//! The ranking boards' records, read from the database the World's events are
//! projected into.
//!
//! The boards are answered on the HTTP side, which has no path into the lobby
//! World's task, so they read the same projection a restart seeds the World
//! from: every player's totals, as `Event::MatchConcluded` left them, ordered by
//! the World's own rule ([`pes_world::records::Records::ranking`]). A board is
//! as current as the event drain, which writes as each turn's events arrive.
//!
//! Ratings and divisions come with each player's totals; a division board keeps
//! only the players standing in the division it asks for.
//!
//! The myClub boards read the teams from the live player records instead
//! ([`PlayerSettings`], which storage seeds at start-up), and the weekly board
//! counts the stored matches finished since the week began.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use pes_era_keyvalue::player_settings::PlayerSettings;
use pes_service_gate::rankings::{ClanStanding, MyClubTeam, Standings, WeeklyBoard};
use pes_storage_sqlite::SqliteStorage;
use pes_world::records::{PlayerStats, RankEntry, Records};
use pes_world::ProfileId;

/// Standings read from one database.
pub struct StoredStandings {
    db: Mutex<SqliteStorage>,
    /// Where the myClub teams are read from.
    settings: PlayerSettings,
    /// The myClub economy, when it is on: the weekly board ranks its weekly
    /// points in its groups.
    economy: Option<pes_era_keyvalue::pes2021_myclub_book::SharedEconomy>,
    /// PES 2017 and PES 2021 players' names, which the profiles table does
    /// not hold: those players are kept by the accounts store.
    accounts: pes_era_keyvalue::account::AccountStore,
}

/// How many of each player's latest matches the weekly board looks through.
/// **Chosen**: a bound on one read; past this many matches in a week, only
/// the latest count.
const WEEKLY_HISTORY: usize = 200;

impl StoredStandings {
    /// `None` when the database cannot be opened, which is reported.
    pub fn open(
        database: &str,
        settings: PlayerSettings,
        economy: Option<pes_era_keyvalue::pes2021_myclub_book::SharedEconomy>,
        accounts: pes_era_keyvalue::account::AccountStore,
    ) -> Option<Arc<dyn Standings>> {
        match SqliteStorage::open(database) {
            Ok(db) => Some(Arc::new(Self {
                db: Mutex::new(db),
                settings,
                economy,
                accounts,
            })),
            Err(e) => {
                tracing::error!(%database, error = %e, "cannot open the database to read rankings");
                None
            }
        }
    }

    #[cfg(test)]
    pub fn over(db: SqliteStorage) -> Self {
        Self {
            db: Mutex::new(db),
            settings: PlayerSettings::default(),
            economy: None,
            accounts: pes_era_keyvalue::account::AccountStore::default(),
        }
    }

    /// Every name a profile id is known by: the profiles table, then the
    /// accounts store for the players it does not hold.
    fn names(&self) -> HashMap<i32, String> {
        let mut names: HashMap<i32, String> = self
            .with_db("player names", |db| db.all_profiles())
            .into_iter()
            .collect();
        for (_, profile, name) in pes_era_keyvalue::pes2021_world::directory(&self.accounts) {
            names.entry(profile.get()).or_insert(name);
        }
        names
    }

    fn with_db<T: Default>(
        &self,
        what: &str,
        read: impl FnOnce(&SqliteStorage) -> Result<T, pes_storage::StorageError>,
    ) -> T {
        let db = self.db.lock().unwrap_or_else(|e| e.into_inner());
        read(&db).unwrap_or_else(|e| {
            tracing::error!(error = %e, what, "ranking read failed; answering an empty board");
            T::default()
        })
    }
}

/// The titles whose players have their own boards (PES5, PES6 and WE2007's
/// in-game ranking pages, `crate::rank_pages`) and so are left off these,
/// which only PES 2017 and PES 2021 read: a PES6 group listed as a PES 2021
/// clan made that client exit as the board loaded (observed).
const OWN_BOARDS: &[&str] = &["pes5", "pes6", "we2007", "we9", "we9le"];

impl StoredStandings {
    /// Whether a profile belongs on `title`'s boards: it is tagged with that
    /// title. A profile with no tag is on no title's board, the rule the web
    /// pages and the World's ranking pools use too (CHOSEN, so the in-game
    /// boards and the web agree). Every login and profile selection writes the
    /// tag, so this only leaves off a profile not played since tags were kept.
    fn title_filter(&self, title: &str) -> impl Fn(i32) -> bool {
        let tags: HashMap<i32, String> = self
            .with_db("profile titles", |db| db.profile_titles())
            .into_iter()
            .collect();
        let title = title.to_string();
        move |profile| match tags.get(&profile) {
            Some(tag) => *tag == title,
            None => false,
        }
    }

    /// Profiles of banned or deleted accounts, left off every board.
    fn unranked(&self) -> std::collections::HashSet<i32> {
        self.with_db("unranked profiles", |db| db.unranked_profiles())
            .into_iter()
            .collect()
    }

    /// Profiles tagged with a title that has its own boards.
    fn elsewhere(&self) -> std::collections::HashSet<i32> {
        self.with_db("profile titles", |db| db.profile_titles())
            .into_iter()
            .filter(|(_, t)| OWN_BOARDS.contains(&t.as_str()))
            .map(|(p, _)| p)
            .collect()
    }
}

impl Standings for StoredStandings {
    fn players(&self, division: Option<&str>) -> Vec<RankEntry> {
        let mut elsewhere = self.elsewhere();
        elsewhere.extend(self.unranked());
        let stats = self.with_db("players", |db| db.all_profile_stats());
        let stats: Vec<_> = stats
            .into_iter()
            .filter(|(p, _)| !elsewhere.contains(p))
            .collect();
        let names = self.names();
        let mut records = Records::default();
        records.restore_stats(stats.into_iter().map(|(p, s)| (ProfileId(p), s)));
        // A division board lists that division's players, ranked among
        // themselves; `NONE` or no division is the whole ranking.
        let wanted = division.filter(|d| *d != "NONE");
        records
            .ranking()
            .into_iter()
            .filter(|(_, stats)| {
                wanted.is_none_or(|d| pes_service_gate::rankings::division_name(stats) == d)
            })
            .enumerate()
            .map(|(i, (profile, stats))| RankEntry {
                rank: i as u32 + 1,
                profile,
                name: names.get(&profile.get()).cloned().unwrap_or_default(),
                stats,
            })
            .collect()
    }

    fn of_title(&self, title: &str) -> Vec<RankEntry> {
        let tagged: std::collections::HashSet<i32> = self
            .with_db("profile titles", |db| db.profile_titles())
            .into_iter()
            .filter(|(_, t)| t == title)
            .map(|(p, _)| p)
            .collect();
        self.players(None)
            .into_iter()
            .filter(|e| tagged.contains(&e.profile.get()))
            .enumerate()
            .map(|(i, e)| RankEntry {
                rank: i as u32 + 1,
                ..e
            })
            .collect()
    }

    fn players_in(&self, division: Option<&str>, title: &str) -> Vec<RankEntry> {
        let keep = self.title_filter(title);
        let mut rows: Vec<RankEntry> = self
            .players(division)
            .into_iter()
            .filter(|e| keep(e.profile.get()))
            .collect();
        for (i, row) in rows.iter_mut().enumerate() {
            row.rank = i as u32 + 1;
        }
        rows
    }

    fn clans_in(&self, title: &str) -> Vec<(u32, ClanStanding)> {
        let keep = self.title_filter(title);
        let kept: Vec<ClanStanding> = self
            .clans()
            .into_iter()
            .map(|(_, c)| c)
            // An owner with no stored profile cannot be placed in a title, so
            // that clan is on no title's board (the untagged-profile rule).
            .filter(|c| c.owner.as_ref().is_some_and(|(p, _)| keep(p.get())))
            .collect();
        ClanStanding::rank(kept)
    }

    fn clans(&self) -> Vec<(u32, ClanStanding)> {
        let elsewhere = self.elsewhere();
        let (groups, members, owners, stats, chosen) = self.with_db("clans", |db| {
            Ok((
                db.all_groups()?,
                db.all_group_members()?,
                db.all_profile_owners()?,
                db.all_profile_stats()?,
                db.last_profiles()?,
            ))
        });
        // A group goes when its owner plays a title with its own boards. A
        // key-value owner has no stored profile row at all, so the test is
        // "owned elsewhere", not "owned here".
        let owned_elsewhere: std::collections::HashSet<u32> = owners
            .iter()
            .filter(|p| elsewhere.contains(&p.profile))
            .map(|p| p.user)
            .collect();
        let owners: Vec<_> = owners
            .into_iter()
            .filter(|p| !elsewhere.contains(&p.profile))
            .collect();
        let groups: Vec<_> = groups
            .into_iter()
            .filter(|g| !owned_elsewhere.contains(&g.owner))
            .collect();
        // A member is an account; its profiles are what play. Lowest slot first,
        // so an account's first profile names it.
        let mut profiles_of: HashMap<u32, Vec<(ProfileId, String)>> = HashMap::new();
        for p in owners {
            profiles_of
                .entry(p.user)
                .or_default()
                .push((ProfileId(p.profile), p.name));
        }
        // A key-value title keeps no `profiles` row: its account has one
        // player, the profile it last chose, which is also the name the World
        // knows it by. Without this its clans were on no board (OBSERVED: a
        // PES 2018 clan with a played match listed no rows).
        let names = self.names();
        for (user, profile) in chosen {
            if !profiles_of.contains_key(&user) && !elsewhere.contains(&profile) {
                let name = names.get(&profile).cloned().unwrap_or_default();
                profiles_of.insert(user, vec![(ProfileId(profile), name)]);
            }
        }
        let stats: HashMap<i32, PlayerStats> = stats.into_iter().collect();
        let mut by_group: HashMap<i32, Vec<u32>> = HashMap::new();
        for (group, user, _role) in members {
            by_group.entry(group).or_default().push(user);
        }
        let clans = groups
            .into_iter()
            .map(|g| {
                let mut clan = ClanStanding {
                    name: g.name,
                    owner: profiles_of.get(&g.owner).and_then(|p| p.first().cloned()),
                    comment: g.comment,
                    recruiting: g.recruiting != 0,
                    ..Default::default()
                };
                for user in by_group.get(&g.group).into_iter().flatten() {
                    for (profile, _) in profiles_of.get(user).into_iter().flatten() {
                        clan.members.push(*profile);
                        if let Some(s) = stats.get(&profile.get()) {
                            clan.add(s);
                        }
                    }
                }
                clan
            })
            .collect();
        ClanStanding::rank(clans)
    }

    /// Every player whose record holds a named myClub team, PES 2017 and PES
    /// 2021 alike (they share the record, `pes_era_keyvalue::pes2021_myclub`).
    fn myclub_teams(&self) -> Vec<(ProfileId, MyClubTeam)> {
        self.teams_where(|_| true)
    }

    fn myclub_teams_in(&self, title: &str) -> Vec<(ProfileId, MyClubTeam)> {
        let keep = self.title_filter(title);
        self.teams_where(|profile| keep(profile.get()))
    }

    fn myclub_weekly(&self, since: i64, group_of: Option<ProfileId>) -> Option<WeeklyBoard> {
        self.weekly_where(since, group_of, |_| true)
    }

    fn myclub_weekly_in(
        &self,
        since: i64,
        group_of: Option<ProfileId>,
        title: &str,
    ) -> Option<WeeklyBoard> {
        let keep = self.title_filter(title);
        self.weekly_where(since, group_of, |profile| keep(profile.get()))
    }

    fn since(&self, since: i64) -> Vec<RankEntry> {
        self.between(since, i64::MAX)
    }

    fn since_in(&self, since: i64, title: &str) -> Vec<RankEntry> {
        self.between_in(since, i64::MAX, title)
    }

    fn between(&self, since: i64, until: i64) -> Vec<RankEntry> {
        self.matches_between(since, until, |_| true)
    }

    fn between_in(&self, since: i64, until: i64, title: &str) -> Vec<RankEntry> {
        let keep = self.title_filter(title);
        self.matches_between(since, until, |profile| keep(profile.get()))
    }
}

impl StoredStandings {
    fn teams_where(&self, keep: impl Fn(ProfileId) -> bool) -> Vec<(ProfileId, MyClubTeam)> {
        self.settings
            .every(pes_era_keyvalue::pes2021_myclub::TEAM_KEY)
            .into_iter()
            .filter(|(pid, _)| keep(ProfileId(*pid as u32 as i32)))
            .filter_map(|(pid, fields)| {
                let get = |k: &str| fields.iter().find(|(f, _)| f == k).map(|(_, v)| v.as_str());
                let name = get("team_name").filter(|n| !n.is_empty())?;
                let id = get("base_team_id")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                Some((
                    ProfileId(pid as u32 as i32),
                    MyClubTeam {
                        id,
                        name: name.to_string(),
                    },
                ))
            })
            .collect()
    }

    /// The weekly points the myClub economy keeps in each wallet record, for
    /// the players whose week is `since` and who did not leave the ranking;
    /// with `group_of`, that player's group
    /// (`pes_era_keyvalue::pes2021_myclub_weekly::board`).
    fn weekly_where(
        &self,
        since: i64,
        group_of: Option<ProfileId>,
        keep: impl Fn(ProfileId) -> bool,
    ) -> Option<WeeklyBoard> {
        use pes_era_keyvalue::pes2021_myclub_weekly as weekly;
        let econ = self.economy.as_ref()?;
        let cat = &econ.0.catalogue;
        let names = self.names();
        let asker = group_of.map(|p| i64::from(p.get() as u32));
        let board = weekly::board_where(
            &cat.config.weekly_season,
            &self.settings,
            since,
            asker,
            |pid| keep(ProfileId(pid as u32 as i32)),
        );
        let rows = board
            .rows
            .into_iter()
            .map(|(pid, points)| {
                let profile = ProfileId(pid as u32 as i32);
                (
                    profile,
                    names.get(&profile.get()).cloned().unwrap_or_default(),
                    points,
                )
            })
            .collect();
        Some(WeeklyBoard {
            rows,
            division: board.division.map(weekly::wire),
            rewards: if board.division.is_some() {
                weekly::reward_rows(cat)
            } else {
                Vec::new()
            },
        })
    }

    fn matches_between(
        &self,
        since: i64,
        until: i64,
        keep: impl Fn(ProfileId) -> bool,
    ) -> Vec<RankEntry> {
        let matches = self.with_db("this week's matches", |db| {
            db.recent_matches(WEEKLY_HISTORY)
        });
        let names = self.names();
        let mut totals: HashMap<ProfileId, PlayerStats> = HashMap::new();
        for record in matches.iter().filter(|m| m.date >= since && m.date < until) {
            for profile in record.participants() {
                totals.entry(profile).or_default().apply(record, profile);
            }
        }
        let out = self.unranked();
        totals.retain(|p, _| !out.contains(&p.get()) && keep(*p));
        let mut records = Records::default();
        records.restore_stats(totals);
        records
            .ranking()
            .into_iter()
            .enumerate()
            .map(|(i, (profile, stats))| RankEntry {
                rank: i as u32 + 1,
                profile,
                name: names.get(&profile.get()).cloned().unwrap_or_default(),
                stats,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_storage::Storage;
    use pes_world::command::MatchEndReason;
    use pes_world::model::{Period, Side};
    use pes_world::records::{MatchRecord, MatchSide};
    use pes_world::{Event, GroupId, MatchId, UserId};

    fn side(profile: i32, goals: u8) -> MatchSide {
        MatchSide {
            profile: ProfileId(profile),
            name: format!("p{profile}"),
            team: None,
            goals: [goals, 0, 0, 0, 0],
            progress: None,
        }
    }

    fn completed(id: u64, home: MatchSide, away: MatchSide) -> Event {
        let record = MatchRecord {
            match_id: MatchId(id),
            date: 1_790_000_000 + id as i64,
            winner: Some(if home.total() > away.total() {
                Side::Home
            } else {
                Side::Away
            }),
            home,
            away,
            reason: MatchEndReason::Normal,
            abandoned_by: None,
            last_period: Period::SecondHalf,
            duration: 0,
            started_at: 0,
            extras: Vec::new(),
            ranked: true,
            coop: None,
            season: 0,
            extra: None,
        };
        Event::MatchCompleted {
            match_id: record.match_id,
            home: record.home.profile,
            away: record.away.profile,
            score: (record.home.total() as u8, record.away.total() as u8),
            record: Some(Box::new(record)),
        }
    }

    /// Players who have played, best first, with the names they were stored
    /// under, and a clan ranked by its members' matches.
    #[test]
    fn the_boards_rank_what_the_database_holds() {
        let mut db = SqliteStorage::in_memory().unwrap();
        let mut seq = 0;
        let mut apply = |db: &mut SqliteStorage, events: Vec<Event>| {
            seq += 1;
            db.apply(seq, &events).unwrap();
        };
        for (profile, user, name) in [(1, 10, "Ana"), (2, 20, "Ben"), (3, 30, "Cy")] {
            apply(
                &mut db,
                vec![Event::ProfileCreated {
                    profile: ProfileId(profile),
                    user: UserId(user),
                    name: name.into(),
                    slot: 0,
                }],
            );
        }
        apply(&mut db, vec![completed(1, side(2, 2), side(1, 0))]);
        apply(&mut db, vec![completed(2, side(2, 1), side(3, 0))]);
        apply(
            &mut db,
            vec![Event::GroupCreated {
                group: GroupId(4),
                by: UserId(10),
                name: "House".into(),
            }],
        );

        let standings = StoredStandings::over(db);
        let players = standings.players(None);
        let order: Vec<(u32, &str)> = players.iter().map(|e| (e.rank, e.name.as_str())).collect();
        assert_eq!(order[0], (1, "Ben"), "two wins rank first: {order:?}");
        assert_eq!(players[0].stats.won, 2);
        assert_eq!(players.len(), 3);

        let clans = standings.clans();
        assert_eq!(clans.len(), 1, "the clan's leader has played");
        assert_eq!(clans[0].1.name, "House");
        assert_eq!(
            clans[0].1.owner.as_ref().map(|(p, n)| (*p, n.as_str())),
            Some((ProfileId(1), "Ana"))
        );
        assert_eq!(clans[0].1.stats.lost, 1);
    }

    /// A key-value title stores no profile row: the clan's owner and members
    /// are the profiles their accounts last chose, and the clan ranks by
    /// their matches.
    #[test]
    fn a_clan_of_a_key_value_title_is_ranked_without_profile_rows() {
        let mut db = SqliteStorage::in_memory().unwrap();
        let mut seq = 0;
        let mut apply = |db: &mut SqliteStorage, events: Vec<Event>| {
            seq += 1;
            db.apply(seq, &events).unwrap();
        };
        for id in [10, 20] {
            apply(
                &mut db,
                vec![
                    Event::ProfileTitled {
                        profile: ProfileId(id),
                        title: "pes2018".into(),
                    },
                    Event::ProfileChosen {
                        user: UserId(id as u32),
                        profile: ProfileId(id),
                    },
                ],
            );
        }
        apply(
            &mut db,
            vec![Event::GroupCreated {
                group: GroupId(4),
                by: UserId(10),
                name: "House".into(),
            }],
        );
        apply(&mut db, vec![completed(1, side(10, 2), side(20, 0))]);
        let standings = StoredStandings::over(db);
        let clans = standings.clans_in("pes2018");
        assert_eq!(clans.len(), 1, "{clans:?}");
        assert_eq!(clans[0].1.name, "House");
    }

    /// A PES6 player and their group are left off the PES 2017/2021 boards.
    #[test]
    fn a_title_with_its_own_boards_is_left_off() {
        let mut db = SqliteStorage::in_memory().unwrap();
        let events = vec![
            Event::ProfileCreated {
                profile: ProfileId(1),
                user: UserId(10),
                name: "Ana".into(),
                slot: 0,
            },
            Event::ProfileCreated {
                profile: ProfileId(2),
                user: UserId(20),
                name: "Ben".into(),
                slot: 0,
            },
            Event::ProfileTitled {
                profile: ProfileId(1),
                title: "pes6".into(),
            },
            Event::ProfileTitled {
                profile: ProfileId(2),
                title: "pes2021".into(),
            },
            Event::GroupCreated {
                group: GroupId(4),
                by: UserId(10),
                name: "rustfc".into(),
            },
            Event::GroupCreated {
                group: GroupId(5),
                by: UserId(20),
                name: "Ben's Clan".into(),
            },
        ];
        db.apply(1, &events).unwrap();
        db.apply(2, &[completed(1, side(2, 1), side(1, 0))])
            .unwrap();
        let standings = StoredStandings::over(db);
        let names: Vec<String> = standings
            .players(None)
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["Ben"]);
        let clans: Vec<String> = standings.clans().into_iter().map(|(_, c)| c.name).collect();
        assert_eq!(clans, ["Ben's Clan"]);
    }

    /// A title's board lists its own players and clans, not another key-value
    /// title's.
    #[test]
    fn a_title_s_board_lists_only_its_own_players_and_clans() {
        let mut db = SqliteStorage::in_memory().unwrap();
        let mut events = Vec::new();
        for (id, user, name, title, group) in [
            (1, 10, "Ana", "pes2019", 4),
            (2, 20, "Ben", "pes2021", 5),
            (3, 30, "Cy", "pes2013", 6),
        ] {
            events.push(Event::ProfileCreated {
                profile: ProfileId(id),
                user: UserId(user),
                name: name.into(),
                slot: 0,
            });
            events.push(Event::ProfileTitled {
                profile: ProfileId(id),
                title: title.into(),
            });
            events.push(Event::GroupCreated {
                group: GroupId(group),
                by: UserId(user),
                name: format!("{name} FC"),
            });
        }
        db.apply(1, &events).unwrap();
        db.apply(2, &[completed(1, side(2, 1), side(1, 0))])
            .unwrap();
        db.apply(3, &[completed(2, side(3, 1), side(2, 0))])
            .unwrap();
        let standings = StoredStandings::over(db);
        let names = |title: &str| -> Vec<String> {
            standings
                .players_in(None, title)
                .into_iter()
                .map(|e| e.name)
                .collect()
        };
        assert_eq!(names("pes2021"), ["Ben"]);
        assert_eq!(names("pes2013"), ["Cy"]);
        let clans = |title: &str| -> Vec<String> {
            standings
                .clans_in(title)
                .into_iter()
                .map(|(_, c)| c.name)
                .collect()
        };
        assert_eq!(clans("pes2021"), ["Ben FC"]);
        assert!(!clans("pes2021").contains(&"Cy FC".to_string()));
    }

    /// The daily and weekly boards count a title's own players' matches, and
    /// a profile with no tag is on no title's board.
    #[test]
    fn the_period_boards_are_scoped_to_the_title() {
        let mut db = SqliteStorage::in_memory().unwrap();
        let mut events = Vec::new();
        for (id, user, name, title) in [
            (1, 10, "Ana", "pes2019"),
            (2, 20, "Ben", "pes2019"),
            (3, 30, "Cy", "pes2021"),
            (4, 40, "Di", "pes2021"),
        ] {
            events.push(Event::ProfileCreated {
                profile: ProfileId(id),
                user: UserId(user),
                name: name.into(),
                slot: 0,
            });
            events.push(Event::ProfileTitled {
                profile: ProfileId(id),
                title: title.into(),
            });
        }
        // An untagged profile that played PES 2021's player.
        events.push(Event::ProfileCreated {
            profile: ProfileId(5),
            user: UserId(50),
            name: "Ed".into(),
            slot: 0,
        });
        db.apply(1, &events).unwrap();
        db.apply(2, &[completed(1, side(1, 2), side(2, 0))])
            .unwrap();
        db.apply(3, &[completed(2, side(3, 1), side(4, 0))])
            .unwrap();
        db.apply(4, &[completed(3, side(5, 1), side(4, 0))])
            .unwrap();
        let standings = StoredStandings::over(db);
        let names = |rows: Vec<RankEntry>| -> Vec<String> {
            let mut n: Vec<String> = rows.into_iter().map(|e| e.name).collect();
            n.sort();
            n
        };
        assert_eq!(names(standings.since_in(0, "pes2019")), ["Ana", "Ben"]);
        assert_eq!(names(standings.since_in(0, "pes2021")), ["Cy", "Di"]);
        assert_eq!(
            names(standings.between_in(0, i64::MAX, "pes2019")),
            ["Ana", "Ben"]
        );
        assert_eq!(standings.since(0).len(), 5, "unscoped still counts all");
        let scoped = pes_service_gate::rankings::ForTitle(
            Arc::new(standings) as Arc<dyn Standings>,
            "pes2019".into(),
        );
        assert_eq!(names(scoped.since(0)), ["Ana", "Ben"]);
        assert_eq!(names(scoped.between(0, i64::MAX)), ["Ana", "Ben"]);
    }

    /// A profile with no title tag is on no title's boards, as on the web.
    #[test]
    fn an_untagged_profile_is_on_no_titles_board() {
        let mut db = SqliteStorage::in_memory().unwrap();
        db.apply(
            1,
            &[Event::ProfileCreated {
                profile: ProfileId(1),
                user: UserId(10),
                name: "Ana".into(),
                slot: 0,
            }],
        )
        .unwrap();
        db.apply(2, &[completed(1, side(1, 1), side(2, 0))])
            .unwrap();
        let standings = StoredStandings::over(db);
        assert!(standings.players_in(None, "pes2021").is_empty());
        assert!(standings.players_in(None, "pes2019").is_empty());
    }

    /// The myClub team list and the weekly board are scoped to the title.
    #[test]
    fn the_myclub_boards_are_scoped_to_the_title() {
        let mut db = SqliteStorage::in_memory().unwrap();
        db.apply(
            1,
            &[
                Event::ProfileTitled {
                    profile: ProfileId(7),
                    title: "pes2017".into(),
                },
                Event::ProfileTitled {
                    profile: ProfileId(8),
                    title: "pes2021".into(),
                },
            ],
        )
        .unwrap();
        let standings = StoredStandings::over(db);
        for pid in [7, 8, 9] {
            standings.settings.save(
                pid,
                pes_era_keyvalue::pes2021_myclub::TEAM_KEY,
                vec![("team_name".into(), format!("Club {pid}"))],
            );
        }
        let teams = |title: &str| -> Vec<i32> {
            standings
                .myclub_teams_in(title)
                .into_iter()
                .map(|(p, _)| p.get())
                .collect()
        };
        assert_eq!(teams("pes2017"), [7]);
        assert_eq!(teams("pes2021"), [8]);
        assert_eq!(standings.myclub_teams().len(), 3);
    }

    /// PES 2015 and PES 2016 each list their own profile of one Steam account
    /// (`account::title_pid` gives them separate ids), with its ranked result.
    #[test]
    fn pes2015_and_pes2016_boards_each_list_their_own_profile() {
        let mut db = SqliteStorage::in_memory().unwrap();
        let pid = |t| pes_era_keyvalue::account::title_pid(t, "76561198101724527").unwrap() as u32;
        let (p15, p16, rival) = (
            pid(pes_proto::Title::Pes2015),
            pid(pes_proto::Title::Pes2016),
            7,
        );
        assert_ne!(p15, p16);
        let mut events = Vec::new();
        for (id, name, title) in [
            (p15, "Fifteen", "pes2015"),
            (p16, "Sixteen", "pes2016"),
            (rival, "Rival", "pes2016"),
        ] {
            events.push(Event::ProfileCreated {
                profile: ProfileId(id as i32),
                user: UserId(id),
                name: name.into(),
                slot: 0,
            });
            events.push(Event::ProfileTitled {
                profile: ProfileId(id as i32),
                title: title.into(),
            });
        }
        db.apply(1, &events).unwrap();
        db.apply(
            2,
            &[completed(1, side(p16 as i32, 2), side(rival as i32, 0))],
        )
        .unwrap();
        let standings = StoredStandings::over(db);
        let names = |title: &str| -> Vec<String> {
            standings
                .players_in(None, title)
                .into_iter()
                .map(|e| e.name)
                .collect()
        };
        assert_eq!(names("pes2016")[0], "Sixteen");
        assert!(names("pes2016").contains(&"Rival".to_string()));
        assert!(!names("pes2016").contains(&"Fifteen".to_string()));
        assert!(!names("pes2015").contains(&"Sixteen".to_string()));
    }

    /// PES 2013's top menu ranks that title's players, by division.
    #[test]
    fn the_pes2013_top_menu_ranks_that_titles_players() {
        let mut db = SqliteStorage::in_memory().unwrap();
        let events = vec![
            Event::ProfileCreated {
                profile: ProfileId(1),
                user: UserId(10),
                name: "Ana".into(),
                slot: 0,
            },
            Event::ProfileCreated {
                profile: ProfileId(2),
                user: UserId(20),
                name: "Ben".into(),
                slot: 0,
            },
            Event::ProfileCreated {
                profile: ProfileId(3),
                user: UserId(30),
                name: "Cy".into(),
                slot: 0,
            },
            Event::ProfileTitled {
                profile: ProfileId(1),
                title: "pes2013".into(),
            },
            Event::ProfileTitled {
                profile: ProfileId(2),
                title: "pes2013".into(),
            },
            Event::ProfileTitled {
                profile: ProfileId(3),
                title: "pes2021".into(),
            },
        ];
        db.apply(1, &events).unwrap();
        db.apply(2, &[completed(1, side(2, 1), side(1, 0))])
            .unwrap();
        let standings = StoredStandings::over(db);
        let mine = standings.of_title("pes2013");
        assert_eq!(
            mine.iter()
                .map(|e| (e.rank, e.name.as_str()))
                .collect::<Vec<_>>(),
            [(1, "Ben"), (2, "Ana")]
        );
        let players: Vec<(i64, String, u32)> = mine
            .into_iter()
            .map(|e| (i64::from(e.profile.get()), e.name, e.stats.current_rating()))
            .collect();
        let doc = pes_proto::KvMessage::parse_payload(
            &pes_era_keyvalue::pes2013_division::top_menu_document(&players),
        );
        let d5: Vec<_> = doc
            .list("div5_rank_list")
            .unwrap()
            .iter()
            .map(|r| r.text("name").unwrap().to_string())
            .collect();
        assert_eq!(d5.len(), 2, "both new players are division 5: {doc:?}");
        assert!(!d5.contains(&"Cy".to_string()));
    }

    /// The weekly board counts only the matches finished since the week
    /// began, and the myClub teams come from the player records.
    #[test]
    fn the_week_and_the_teams() {
        let mut db = SqliteStorage::in_memory().unwrap();
        let events = vec![
            Event::ProfileCreated {
                profile: ProfileId(1),
                user: UserId(10),
                name: "Ana".into(),
                slot: 0,
            },
            Event::ProfileCreated {
                profile: ProfileId(2),
                user: UserId(20),
                name: "Ben".into(),
                slot: 0,
            },
        ];
        db.apply(1, &events).unwrap();
        // Match 1 (Ben beats Ana) is dated a second before match 2 (Ana beats
        // Ben); the week starts between them.
        db.apply(2, &[completed(1, side(2, 1), side(1, 0))])
            .unwrap();
        db.apply(3, &[completed(2, side(1, 2), side(2, 0))])
            .unwrap();
        let mut standings = StoredStandings::over(db);
        let week = standings.since(1_790_000_002);
        let order: Vec<(&str, u32)> = week
            .iter()
            .map(|e| (e.name.as_str(), e.stats.points()))
            .collect();
        assert_eq!(order, [("Ana", 3), ("Ben", 0)]);
        assert_eq!(standings.since(1_790_000_000).len(), 2);

        let settings = PlayerSettings::default();
        let team = |name: &str| {
            vec![
                ("team_name".to_string(), name.to_string()),
                ("base_team_id".to_string(), "101".to_string()),
            ]
        };
        settings.save(
            2,
            pes_era_keyvalue::pes2021_myclub::TEAM_KEY,
            team("Ben FC"),
        );
        settings.save(1, pes_era_keyvalue::pes2021_myclub::TEAM_KEY, team(""));
        standings.settings = settings;
        assert_eq!(
            standings.myclub_teams(),
            [(
                ProfileId(2),
                MyClubTeam {
                    id: 101,
                    name: "Ben FC".into()
                }
            )]
        );
    }

    /// A PES 2021 player is held by the accounts store, not the profiles
    /// table, and a board names them from it (OBSERVED before: the Weekly
    /// eFootball League board's only row had an empty User Name).
    #[test]
    fn a_player_kept_by_the_accounts_store_is_named_on_the_boards() {
        let accounts = pes_era_keyvalue::account::AccountStore::default();
        assert!(accounts.create_for("76561198101724527", "210421"));
        let (_, steam, _) = pes_era_keyvalue::pes2021_world::directory(&accounts)
            .pop()
            .expect("a player");
        let mut db = SqliteStorage::in_memory().unwrap();
        db.apply(
            1,
            &[Event::ProfileCreated {
                profile: ProfileId(1),
                user: UserId(10),
                name: "Ana".into(),
                slot: 0,
            }],
        )
        .unwrap();
        db.apply(2, &[completed(1, side(steam.get(), 1), side(1, 0))])
            .unwrap();
        let mut standings = StoredStandings::over(db);
        standings.accounts = accounts;
        let names: Vec<(i32, String)> = standings
            .since(0)
            .into_iter()
            .map(|e| (e.profile.get(), e.name))
            .collect();
        assert_eq!(
            names,
            [(steam.get(), "210421".to_string()), (1, "Ana".to_string())]
        );
        assert!(standings
            .players(None)
            .iter()
            .any(|e| e.profile == steam && e.name == "210421"));
    }
}
