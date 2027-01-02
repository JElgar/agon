//! Table tennis: how it is usually scored (see [`crate::racket`]).

use crate::racket::{RacketFormat, RacketPointEvent, RacketScore, RacketSport};

/// TableTennis's [`Sport`](crate::sport::Sport) implementation.
pub struct TableTennis;

impl RacketSport for TableTennis {
    /// Best of five games to 11, two clear.
    fn default_format() -> RacketFormat {
        RacketFormat::games(11, Some(3))
    }
    /// The serve changes sides every two points, then every point once both
    /// sides are one short of the target. Whoever served second in one game
    /// serves first in the next.
    fn serve_changes(
        score: &RacketScore,
        point: &RacketPointEvent,
        _server_side_id: &str,
        format: &RacketFormat,
    ) -> Option<bool> {
        // A game at nil-nil has just been opened by winning the one before.
        let current = score.games_finished();
        let game_over = score.games.values().all(|points| points[current] == 0);
        let game = if game_over { current - 1 } else { current };
        let mut winner = 0;
        let mut loser = 0;
        for (id, points) in &score.games {
            if *id == point.side_id {
                winner = points[game];
            } else {
                loser = points[game];
            }
        }

        let before = changes_by(winner - 1, loser, format);
        let after = if game_over {
            // The game's first server, the other way round.
            1
        } else {
            changes_by(winner, loser, format)
        };
        Some(before % 2 != after % 2)
    }
}

/// How many times the serve has changed sides in a game at `a` points to `b`.
fn changes_by(a: u32, b: u32, format: &RacketFormat) -> u32 {
    let deuce = format.points_per_game.saturating_sub(1);
    if a >= deuce && b >= deuce {
        a + b - deuce
    } else {
        (a + b) / 2
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::racket::RacketLiveEvent;
    use crate::sport::Sport;
    use chrono::Utc;

    /// Folds a character per point won, with `first` serving the first and
    /// every other point served by the score's own `server_side_id`. The second
    /// value is who serves each point, then the one after: `-` is nobody.
    fn play(points: &str, first: &str, format: &RacketFormat) -> (RacketScore, String) {
        let at = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
        let mut score = TableTennis::new_score(&["a".into(), "b".into()]);
        let mut server = first.to_string();
        let mut servers = server.clone();
        for side in points.chars() {
            let point = RacketLiveEvent::Point(RacketPointEvent {
                side_id: side.into(),
                server_side_id: Some(server.clone()),
                player_id: None,
                point_kind: None,
            });
            TableTennis::apply_event(&mut score, at, &point, Some(format));
            match &score.server_side_id {
                Some(next) => server = next.clone(),
                None => return (score, servers + "-"),
            }
            servers += &server;
        }
        (score, servers)
    }

    fn servers(points: &str) -> String {
        play(points, "a", &RacketFormat::games(11, Some(3))).1
    }

    #[test]
    fn the_serve_changes_every_two_points() {
        assert_eq!(servers("aaaaab"), "aabbaab");
    }

    #[test]
    fn the_serve_changes_every_point_from_ten_all() {
        let ten_all = "ab".repeat(10);
        let served = servers(&format!("{ten_all}abab"));
        // Points 19 and 20 are b's, then a, b, a, b.
        assert_eq!(&served[18..], "bbababa");
    }

    #[test]
    fn a_shorter_game_reaches_every_point_serving_sooner() {
        let format = RacketFormat::games(5, Some(3));
        let (_, served) = play("abababbab", "a", &format);
        // 3-4, 4-4, 4-5 and 5-5.
        assert_eq!(&served[7..], "bab");
    }

    #[test]
    fn the_second_server_is_expected_to_serve_first_in_the_next_game() {
        let game = "a".repeat(11);
        assert_eq!(&servers(&format!("{game}bbb"))[11..], "bbaa");
        assert_eq!(&servers(&game.repeat(2))[22..], "a");
        assert_eq!(&servers(&game.repeat(3))[33..], "-");
        // The same after a game that went past ten all.
        let long = format!("{}aa", "ab".repeat(10));
        assert_eq!(&servers(&long)[22..], "b");
        assert_eq!(
            &play(&long, "b", &TableTennis::default_format()).1[22..],
            "a"
        );
    }

    #[test]
    fn a_game_opened_by_the_other_side_carries_on_from_there() {
        let mut score = play(&"a".repeat(11), "a", &TableTennis::default_format()).0;
        assert_eq!(score.server_side_id.as_deref(), Some("b"));
        let mut server = "a".to_string();
        let mut served = String::new();
        for _ in 0..4 {
            served += &server;
            let point = RacketPointEvent {
                side_id: "a".into(),
                server_side_id: Some(server),
                player_id: None,
                point_kind: None,
            };
            TableTennis::apply_event(&mut score, Utc::now(), &RacketLiveEvent::Point(point), None);
            server = score.server_side_id.clone().unwrap();
        }
        assert_eq!(served, "aabb");
    }
}
