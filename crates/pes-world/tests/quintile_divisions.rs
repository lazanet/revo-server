//! `[ranking] division = "quintiles"`. The scoring rules are one
//! process-wide setting, so every case is in this file's single test.

use pes_world::ids::ProfileId;
use pes_world::records::{
    division_thresholds, DivisionBasis, PlayerStats, PointsRule, RankTies, RankingRules, Records,
};

/// A player whose points are `5 + 7 * goals` under [`PointsRule::Goals`].
fn player(goals: u32) -> PlayerStats {
    PlayerStats {
        played: 1,
        won: 1,
        goals_for: goals,
        ..PlayerStats::default()
    }
}

fn divisions(records: &Records, ids: &[i32]) -> Vec<u8> {
    ids.iter()
        .map(|id| records.stats(ProfileId(*id)).fixed_division())
        .collect()
}

fn load(goals: &[u32]) -> Records {
    let mut records = Records::default();
    records.restore_stats(
        goals
            .iter()
            .enumerate()
            .map(|(i, g)| (ProfileId(i as i32 + 1), player(*g))),
    );
    records.refresh_quintiles();
    records
}

#[test]
fn quintile_divisions() {
    pes_world::records::set_scoring(RankingRules {
        points: PointsRule::Goals,
        ties: RankTies::Points,
        division: DivisionBasis::Quintiles,
        ..RankingRules::default()
    });

    // Ten players, two per division, best first.
    let records = load(&[10, 9, 8, 7, 6, 5, 4, 3, 2, 1]);
    assert_eq!(
        divisions(&records, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]),
        vec![4, 4, 3, 3, 2, 2, 1, 1, 0, 0]
    );

    // Equal points share the division of the best of them: ranks 1, 2, 2, 2
    // and 5, and each division holds a fifth of five, one player.
    let tied = load(&[10, 9, 9, 9, 1]);
    assert_eq!(divisions(&tied, &[1, 2, 3, 4, 5]), vec![4, 3, 3, 3, 0]);

    // Fewer than five players: the best is in the top division, and nobody
    // is placed below what their count of better players says.
    assert_eq!(divisions(&load(&[5]), &[1]), vec![4]);
    assert_eq!(divisions(&load(&[5, 4]), &[1, 2]), vec![4, 2]);
    assert_eq!(divisions(&load(&[5, 4, 3]), &[1, 2, 3]), vec![4, 3, 1]);

    // A player with no counted match is in division 0 and not in the cut.
    let mut with_unranked = load(&[10, 9, 8, 7, 6]);
    with_unranked.restore_stats([(ProfileId(99), PlayerStats::default())]);
    with_unranked.refresh_quintiles();
    assert_eq!(
        divisions(&with_unranked, &[1, 2, 3, 4, 5, 99]),
        vec![4, 3, 2, 1, 0, 0]
    );

    // No ranked player at all.
    let empty = load(&[]);
    assert_eq!(empty.stats(ProfileId(1)).fixed_division(), 0);

    // The page thresholds follow the cut: 4 holds the top two of ten.
    load(&[10, 9, 8, 7, 6, 5, 4, 3, 2, 1]);
    // goals 9 -> 68 points, goals 7 -> 54, goals 5 -> 40, goals 3 -> 26.
    assert_eq!(division_thresholds(), [26, 40, 54, 68]);

    // The default basis is the observed thresholds, whatever was loaded.
    pes_world::records::set_scoring(RankingRules::default());
    assert_eq!(division_thresholds(), [250, 450, 600, 750]);
}
