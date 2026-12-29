import Toybox.Lang;

//! Real per-match data — sides and per-side player rosters — fetched once
//! a match is picked in MatchPickerView (`MatchApiClient.fetchMatch`).
//! Replaces MockRoster now that a real scoring event needs real ids
//! (`side_id`, `scorer_player_id`, `assist_player_id` — see
//! `agon_service::detailed_score::football::FootballGoalEvent`), not
//! MockRoster's display-only fake names.
//!
//! `side0`/`side1` map onto GoalFlow's existing `:home`/`:away` Symbol
//! convention as the on-screen left/right side — `Match.sides` has no
//! actual home/away concept on the server side, so `populateFrom` starts
//! from array position (`sides[0]`/`sides[1]`) and then re-orients
//! (`orientSides`) so the viewer's own side, if they're a player on this
//! match, ends up on the left/`side0` — scoring for "your side" should
//! read left-to-right the way the wearer expects, not however the server
//! happened to order `sides`.
//!
//! An instance held on `agonApp` (`getApp().matchContext`), not a
//! `module`/`static`-anything: this needs plain mutable state written
//! once (by the picker) and read from several other files afterwards,
//! and instance vars accessed through `self` are the one pattern in this
//! app already proven to work everywhere (unlike a class's own `const`
//! from a `static function` — see DeviceAuth.mc's doc comment).
class MatchContext {

    var matchId as String;
    var side0Id as String;
    var side0Name as String;
    var side1Id as String;
    var side1Name as String;
    //! Each entry is a Dictionary{"id" => String, "name" => String}.
    var side0Players as Array;
    var side1Players as Array;
    //! The match's configured `num_halves` (`match.format`, `sport ==
    //! "Football"`) — 2 whenever no format was set, or it's some other
    //! sport. Only consulted by `agonMenuDelegate.buildMainMenu` to skip
    //! offering a half-time break for a 1-half match.
    var numHalves as Number;
    //! The viewer's own internal user id (`GET /users/me`, resolved once
    //! by `MatchPickerView` before a match is even picked) — `null` until
    //! `setMyUserId` is called. Kept here, not just passed into
    //! `populateFrom` directly, so a *later* `populateFrom` (a mid-match
    //! roster refresh, `LiveApiClient.refreshRoster`) re-orients the same
    //! way without every caller needing to thread the id through again.
    var myUserId as String?;
    //! The tournament this match is a round or fixture of — `null` for a
    //! standalone match. Taken from `Match.tournament` on every
    //! `populateFrom`, so `TournamentFollower` knows which tournament to
    //! follow from one match to the next.
    var tournamentId as String?;
    var tournamentName as String?;
    //! 0-based, as on the wire.
    var tournamentRound as Number?;

    function initialize() {
        matchId = "";
        side0Id = "";
        side0Name = "Home";
        side1Id = "";
        side1Name = "Away";
        side0Players = [];
        side1Players = [];
        myUserId = null;
        numHalves = 2;
        tournamentId = null;
        tournamentName = null;
        tournamentRound = null;
    }

    //! Back to the defaults (keeping `myUserId`) before `populateFrom`
    //! loads the next match of a tournament, so nothing of the previous
    //! match's sides or format carries over.
    function clearMatch() as Void {
        matchId = "";
        side0Id = "";
        side0Name = "Home";
        side1Id = "";
        side1Name = "Away";
        side0Players = [];
        side1Players = [];
        numHalves = 2;
        tournamentId = null;
        tournamentName = null;
        tournamentRound = null;
    }

    //! Whether the viewer is on either side of this match. `false` for an
    //! organiser scoring a match they aren't playing in, and before
    //! `myUserId` is known.
    function viewerPlays() as Boolean {
        if (myUserId == null) {
            return false;
        }
        var userId = myUserId as String;
        return isPlayerOnSide1(userId) || isPlayerOnSide(side0Players, userId);
    }

    function isPlayerOnSide(players as Array, userId as String) as Boolean {
        var i = 0;
        while (i < players.size()) {
            if (((players[i] as Dictionary).get("id") as String).equals(userId)) {
                return true;
            }
            i += 1;
        }
        return false;
    }

    //! Set once, by `MatchMenuDelegate.onMatchDetails`, right before the
    //! first `populateFrom` for whichever match was just picked — see
    //! `myUserId`'s own doc comment on why this is separate from
    //! `populateFrom` itself.
    function setMyUserId(userId as String) as Void {
        myUserId = userId;
    }

    //! Parse a `GET /matches/:id` response body into this context. Assumes
    //! exactly two sides — `Match.sides` is documented as "always present
    //! — score needs them", and football always has exactly two.
    function populateFrom(match as Dictionary) as Void {
        var id = match.get("id");
        if (id != null) {
            matchId = id as String;
        }

        var sides = match.get("sides");
        if (sides != null) {
            var sidesArray = sides as Array;
            if (sidesArray.size() > 0) {
                populateSide(sidesArray[0] as Dictionary, true);
            }
            if (sidesArray.size() > 1) {
                populateSide(sidesArray[1] as Dictionary, false);
            }
        }

        var tournament = match.get("tournament");
        if (tournament != null) {
            var tournamentDict = tournament as Dictionary;
            tournamentId = tournamentDict.get("tournament_id") as String or Null;
            tournamentName = tournamentDict.get("tournament_name") as String or Null;
            tournamentRound = tournamentDict.get("round") as Number or Null;
        }

        var format = match.get("format");
        if (format != null) {
            var formatDict = format as Dictionary;
            if ((formatDict.get("sport") as String).equals("Football")) {
                var halves = formatDict.get("num_halves");
                if (halves != null) {
                    numHalves = halves as Number;
                }
            }
        }

        side0Players = [];
        side1Players = [];
        var players = match.get("players");
        if (players != null) {
            var playersArray = players as Array;
            var i = 0;
            while (i < playersArray.size()) {
                addPlayer(playersArray[i] as Dictionary);
                i += 1;
            }
        }

        orientSides();
    }

    //! Swaps side0/side1 (id, name, and players together) so the viewer's
    //! own side — if `myUserId` is set *and* actually a player on this
    //! match — ends up on the left/`side0`, regardless of which one the
    //! server happened to list first. A no-op (positional order stands)
    //! when `myUserId` isn't known yet, or isn't on either side — e.g.
    //! scoring a match the wearer isn't playing in.
    function orientSides() as Void {
        if (myUserId == null) {
            return;
        }
        if (isPlayerOnSide1(myUserId as String)) {
            swapSides();
        }
    }

    //! `true` only if `userId` is on side1 specifically — side0 (already
    //! on the left, nothing to do) and "not a player on this match at
    //! all" both fall through to `false`, and `orientSides` treats both
    //! the same way: no swap.
    function isPlayerOnSide1(userId as String) as Boolean {
        return isPlayerOnSide(side1Players, userId);
    }

    function swapSides() as Void {
        var tmpId = side0Id;
        var tmpName = side0Name;
        var tmpPlayers = side0Players;
        side0Id = side1Id;
        side0Name = side1Name;
        side0Players = side1Players;
        side1Id = tmpId;
        side1Name = tmpName;
        side1Players = tmpPlayers;
    }

    function playersFor(side as Symbol) as Array {
        if (side == :home) {
            return side0Players;
        }
        return side1Players;
    }

    function sideIdFor(side as Symbol) as String {
        if (side == :home) {
            return side0Id;
        }
        return side1Id;
    }

    function sideNameFor(side as Symbol) as String {
        if (side == :home) {
            return side0Name;
        }
        return side1Name;
    }

    //! "<side0> vs <side1>" — used as the recorded activity's name
    //! (`ActivityRecorder.start`) so a match's Garmin Connect (and, once
    //! synced, Strava) title reads as the actual fixture rather than a
    //! bare "Football". Falls back to the `Home`/`Away` defaults from
    //! `initialize` if called before `populateFrom` — still a sensible
    //! title, just not this match's real side names.
    function matchName() as String {
        // One activity spans the whole tournament, so it carries the
        // tournament's name rather than whichever match it began in.
        if (tournamentName != null) {
            return tournamentName as String;
        }
        return side0Name + " vs " + side1Name;
    }

    //! A side's display name. A side with no team, capped at 1 or 2
    //! players, shows its players' names from `roster_preview`. Otherwise:
    //! its custom `name`, else `team_name` ("Deleted team" if `team_id` is
    //! set without one). The API only returns the custom name, so this
    //! mirrors the web app's `sideDisplayName`. `null` when none apply,
    //! leaving the Home/Away default in place.
    function sideDisplayName(side as Dictionary) as String? {
        var players = playerNames(side);
        if (players != null) {
            return players;
        }
        var name = side.get("name");
        if (name != null) {
            return name as String;
        }
        var teamName = side.get("team_name");
        if (teamName != null) {
            return teamName as String;
        }
        if (side.get("team_id") != null) {
            return "Deleted team";
        }
        return null;
    }

    //! The names of a small side's players, or `null` for a team's side, a
    //! bigger one, or one nobody is on yet.
    function playerNames(side as Dictionary) as String? {
        var maxPlayers = side.get("max_players");
        if (side.get("team_id") != null || maxPlayers == null || (maxPlayers as Number) > 2) {
            return null;
        }
        var roster = side.get("roster_preview");
        if (roster == null) {
            return null;
        }
        var players = roster as Array<Dictionary>;
        if (players.size() == 1) {
            return players[0].get("name") as String;
        }
        if (players.size() == 2) {
            return (players[0].get("name") as String) + " & " + (players[1].get("name") as String);
        }
        return null;
    }

    function populateSide(side as Dictionary, isFirst as Boolean) as Void {
        var id = side.get("id");
        var name = sideDisplayName(side);
        if (isFirst) {
            if (id != null) {
                side0Id = id as String;
            }
            if (name != null) {
                side0Name = name;
            }
        } else {
            if (id != null) {
                side1Id = id as String;
            }
            if (name != null) {
                side1Name = name;
            }
        }
    }

    //! Appends to `side0Players`/`side1Players` — a no-op for a player with
    //! no `side_id` yet (invited but unassigned) or one on neither known
    //! side.
    function addPlayer(player as Dictionary) as Void {
        var sideId = player.get("side_id");
        if (sideId == null) {
            return;
        }
        var entry = playerEntry(player);
        if (entry == null) {
            return;
        }
        var sideIdStr = sideId as String;
        if (sideIdStr.equals(side0Id)) {
            side0Players = side0Players.add(entry);
        } else if (sideIdStr.equals(side1Id)) {
            side1Players = side1Players.add(entry);
        }
    }

    //! `null` for a malformed `member` entry — shouldn't happen against a
    //! real API response, but this parses arbitrary JSON, so it's not
    //! assumed. `member` is a discriminated union (see `agon_service`'s
    //! `Member`): a linked account's display name is `name`, an external
    //! (no-account) player's is `display_name`.
    function playerEntry(player as Dictionary) as Dictionary? {
        var member = player.get("member");
        if (member == null) {
            return null;
        }
        var memberDict = member as Dictionary;
        var id = memberDict.get("id");
        if (id == null) {
            return null;
        }
        var name = memberName(memberDict);
        if (name == null) {
            name = "Player";
        }
        return { "id" => id, "name" => name };
    }

    //! The display name out of a `member` Dictionary — `name` for a linked
    //! account, `display_name` for an external (no-account) player. A
    //! plain function (not inlined into `playerEntry`) so `name`'s local
    //! type is inferred from this function's own declared return type
    //! rather than from a bare `null` literal — Monkey C doesn't allow
    //! explicit `as Type` annotations on local variables at all ("Local
    //! variable types are inferred" — a real compiler error hit while
    //! writing this), so a local that starts out possibly-null needs to
    //! infer that from somewhere with a real declared type.
    function memberName(member as Dictionary) as Object? {
        var type = member.get("type");
        if (type != null && (type as String).equals("User")) {
            return member.get("name");
        }
        return member.get("display_name");
    }
}
