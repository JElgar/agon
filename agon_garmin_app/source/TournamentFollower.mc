import Toybox.Application.Storage;
import Toybox.Attention;
import Toybox.Lang;
import Toybox.System;
import Toybox.WatchUi;

//! `agonView` ticks once a second, so this is every 10 seconds.
const FOLLOW_EVERY_TICKS = 10;

//! How often the open match is re-read once it is known to be in a
//! tournament.
const ROSTER_EVERY_TICKS = 30;

//! Follows a tournament from match to match with one continuous activity.
//!
//! A tournament's matches are ordinary matches that carry a `tournament`
//! (`MatchContext.tournamentId`). While one is open on the score screen,
//! `onTick` (every `FOLLOW_EVERY_TICKS` ticks of `agonView`'s timer) asks
//! which in-progress matches of that tournament the wearer plays in:
//!
//! - the open match is still among them: nothing to do;
//! - it is not (it ended, or was converted into a round and the next round
//!   opened) for two polls in a row, because the search index can lag a
//!   few seconds: one other match is switched to by itself, several are
//!   offered as a menu, none leaves the watch waiting for the next one.
//!
//! Switching only changes which match scores and which match the metrics
//! go to. The recording is never stopped; each switch closes a lap, so the
//! saved activity splits per match.
//!
//! A wearer who plays in the open match follows their own matches. One who
//! does not (an organiser scoring a round they sit out) follows the
//! tournament's matches: when the open one ends the watch says so, and the
//! next match to start is opened by itself. If the wearer is not in that
//! match the activity stays paused, so no heart rate or distance is
//! recorded against it; it resumes when they reach a match they play in.
//!
//! Between matches the activity is paused by default, like half-time, and
//! resumes when the next match's half is running. The "Auto-pause"
//! menu item turns that off for one continuous timer.
class TournamentFollower {

    const PAUSE_BETWEEN_MATCHES_KEY = "pauseBetweenMatches";

    var _apiClient as MatchApiClient;
    //! Polls in a row that did not list the open match.
    var _misses as Number;
    //! A switch or a chooser is already under way.
    var _busy as Boolean;
    //! The open match ended and nothing has followed it yet.
    var waiting as Boolean;
    //! The activity was paused by the end of a match, so the next match
    //! picks it up when its half is running (`LiveApiClient.onScore`).
    var _resumeOnScore as Boolean;
    //! The poll in flight lists every in-progress match of the tournament,
    //! not just the wearer's.
    var _queryAll as Boolean;
    //! A chooser is on screen, or the wearer backed out of the one the
    //! follower opened and wants to pick by hand ("Switch match").
    var _choosing as Boolean;
    var _declined as Boolean;

    //! A chooser being assembled: the lists still to fetch, what they have
    //! returned and whether it is every tournament match or the wearer's.
    var _chooserQueries as Array;
    var _chooserItems as Array;
    var _chooserMine as Array;
    var _chooserAll as Boolean;
    var _chooserFetchingMine as Boolean;

    function initialize() {
        _apiClient = new MatchApiClient();
        _misses = 0;
        _busy = false;
        waiting = false;
        _resumeOnScore = false;
        _queryAll = false;
        _choosing = false;
        _declined = false;
        _chooserQueries = [];
        _chooserItems = [];
        _chooserMine = [];
        _chooserAll = false;
        _chooserFetchingMine = false;
    }

    //! A match was picked from the picker: nothing carried over.
    function reset() as Void {
        _misses = 0;
        _busy = false;
        waiting = false;
        _resumeOnScore = false;
        _choosing = false;
        _declined = false;
    }

    function isActive() as Boolean {
        return getApp().matchContext.tournamentId != null;
    }

    function pausesBetweenMatches() as Boolean {
        var value = Storage.getValue(PAUSE_BETWEEN_MATCHES_KEY);
        return value == null || (value as Boolean);
    }

    function setPausesBetweenMatches(pause as Boolean) as Void {
        Storage.setValue(PAUSE_BETWEEN_MATCHES_KEY, pause);
    }

    //! `true` once, for the first score of a match the wearer plays in, if
    //! the activity was left paused between matches.
    function takeResumeOnScore() as Boolean {
        if (!_resumeOnScore || !getApp().matchContext.viewerPlays()) {
            return false;
        }
        _resumeOnScore = false;
        return true;
    }

    //! Whether the wearer should be recording during the match being
    //! shown: not while following a tournament match they are not in.
    function mayRecord() as Boolean {
        return !isActive() || getApp().matchContext.viewerPlays();
    }

    function onTick() as Void {
        var context = getApp().matchContext;
        if (!isActive() || _busy || _choosing || context.myUserId == null) {
            return;
        }
        _queryAll = !context.viewerPlays();
        fetchInProgress();
    }

    function fetchInProgress() as Void {
        var context = getApp().matchContext;
        var userId = _queryAll ? null : context.myUserId;
        _apiClient.fetchTournamentMatches(context.tournamentId as String, userId, "in_progress", method(:onPlaying));
    }

    function onPlaying(responseCode as Number, data as Dictionary or String or Null) as Void {
        if (_busy || responseCode != 200 || data == null) {
            return;
        }
        var items = (data as Dictionary).get("items") as Array or Null;
        if (items == null) {
            return;
        }
        var list = buildMatchList(items as Array);
        var openId = getApp().matchContext.matchId;
        // Full-time ends the match for the wearer right away, without
        // waiting for the finish request to show up in the search index, so
        // it is never counted as still going.
        var ended = waiting || getApp().score.period == FootballScore.PERIOD_FULL_TIME;
        if (!ended) {
            if (containsMatch(list, openId)) {
                _misses = 0;
                return;
            }
            if (_queryAll && getApp().score.period == FootballScore.PERIOD_NOT_STARTED) {
                // Not kicked off, so not expected in the in-progress list.
                return;
            }
            _misses += 1;
            if (_misses < 2) {
                return;
            }
        } else {
            list = withoutMatch(list, openId);
        }
        if (list.size() == 1) {
            switchTo((list[0] as Dictionary).get("id") as String);
        } else if (list.size() > 1) {
            if (!waiting) {
                endOpenMatch();
            }
            if (!_declined) {
                openChooser(false);
            }
        } else if (!waiting) {
            endOpenMatch();
        } else if (!_queryAll) {
            // None of the wearer's matches is next: another match they sit
            // out may have started.
            _queryAll = true;
            fetchInProgress();
        }
    }

    function withoutMatch(list as Array, matchId as String) as Array {
        var kept = [];
        var i = 0;
        while (i < list.size()) {
            if (!((list[i] as Dictionary).get("id") as String).equals(matchId)) {
                kept = kept.add(list[i]);
            }
            i += 1;
        }
        return kept;
    }

    function containsMatch(list as Array, matchId as String) as Boolean {
        var i = 0;
        while (i < list.size()) {
            if (((list[i] as Dictionary).get("id") as String).equals(matchId)) {
                return true;
            }
            i += 1;
        }
        return false;
    }

    //! The open match is over and nothing has taken its place yet.
    function endOpenMatch() as Void {
        waiting = true;
        // Send what was sampled to the match it belongs to.
        getApp().metricUploader.flush();
        if (pausesBetweenMatches() && getApp().activityRecorder.isRecording()) {
            getApp().activityRecorder.markLap();
            getApp().activityRecorder.pause();
            _resumeOnScore = true;
        }
        buzz();
        WatchUi.requestUpdate();
    }

    //! Load `matchId` and make it the match being scored.
    function switchTo(matchId as String) as Void {
        if (matchId.equals(getApp().matchContext.matchId)) {
            waiting = false;
            _misses = 0;
            return;
        }
        _busy = true;
        _apiClient.fetchMatch(matchId, method(:onSwitched));
    }

    function onSwitched(responseCode as Number, data as Dictionary or String or Null) as Void {
        _busy = false;
        if (responseCode != 200 || data == null) {
            return;
        }
        var app = getApp();
        var recorder = app.activityRecorder;
        // Samples gathered so far belong to the match that is ending.
        app.metricUploader.flush();
        if (!waiting) {
            recorder.markLap();
        }
        app.matchContext.clearMatch();
        app.matchContext.populateFrom(data as Dictionary);
        app.score.reset();
        app.liveApiClient.setMatch(app.matchContext.matchId);
        waiting = false;
        _declined = false;
        _misses = 0;
        if (!app.matchContext.viewerPlays() && recorder.isRecording()) {
            // Not in this match: no heart rate or distance for it.
            recorder.markLap();
            recorder.pause();
            _resumeOnScore = true;
        }
        buzz();
        WatchUi.requestUpdate();
    }

    function buzz() as Void {
        if ((Attention has :vibrate) && System.getDeviceSettings().vibrateOn) {
            Attention.vibrate([new Attention.VibeProfile(75, 400)]);
        }
    }

    //! Fetch the matches to choose between, then show them as a menu.
    //! `all` lists everyone's matches, otherwise only the wearer's.
    function openChooser(all as Boolean) as Void {
        var context = getApp().matchContext;
        if (!isActive() || context.myUserId == null) {
            return;
        }
        _busy = true;
        _chooserAll = all;
        _chooserItems = [];
        _chooserMine = [];
        _chooserQueries = ["in_progress", "scheduled"];
        // The wearer's own matches are always fetched, to default to them;
        // the full list is fetched too for "All tournament matches".
        _chooserFetchingMine = true;
        nextChooserQuery();
    }

    function nextChooserQuery() as Void {
        if (_chooserQueries.size() == 0) {
            if (_chooserFetchingMine && _chooserAll) {
                _chooserFetchingMine = false;
                _chooserQueries = ["in_progress", "scheduled"];
            } else {
                showChooser();
                return;
            }
        }
        var status = _chooserQueries[0] as String;
        _chooserQueries = _chooserQueries.slice(1, null);
        var context = getApp().matchContext;
        var userId = null;
        if (_chooserFetchingMine || !_chooserAll) {
            userId = context.myUserId;
        }
        _apiClient.fetchTournamentMatches(context.tournamentId as String, userId, status, method(:onChooserPage));
    }

    function onChooserPage(responseCode as Number, data as Dictionary or String or Null) as Void {
        if (responseCode == 200 && data != null) {
            var items = (data as Dictionary).get("items") as Array or Null;
            if (items != null) {
                var page = buildMatchList(items as Array);
                var i = 0;
                while (i < page.size()) {
                    if (_chooserFetchingMine) {
                        _chooserMine = _chooserMine.add(page[i]);
                    } else {
                        _chooserItems = _chooserItems.add(page[i]);
                    }
                    i += 1;
                }
            }
        }
        nextChooserQuery();
    }

    function showChooser() as Void {
        _busy = false;
        _choosing = true;
        var menu = new WatchUi.Menu2({ :title => "Switch match" });
        var openId = getApp().matchContext.matchId;
        var items = _chooserAll ? _chooserItems : _chooserMine;
        var sorted = sortMatches(items);
        var i = 0;
        while (i < sorted.size()) {
            var match = sorted[i] as Dictionary;
            // Short enough for the row: the round is in the name.
            var label = matchTimeLabel(match);
            if ((match.get("id") as String).equals(openId)) {
                label = "Open · " + label;
            } else if (containsMatch(_chooserMine, match.get("id") as String)) {
                label = "You · " + label;
            }
            menu.addItem(new WatchUi.MenuItem(match.get("name") as String, label, match.get("id") as String, {}));
            i += 1;
        }
        if (!_chooserAll) {
            menu.addItem(new WatchUi.MenuItem("All tournament matches", null, :all_matches, {}));
        }
        if (sorted.size() == 0) {
            menu.addItem(new WatchUi.MenuItem("No other matches", null, :none, {}));
        }
        WatchUi.pushView(menu, new TournamentChooserDelegate(), WatchUi.SLIDE_UP);
    }
}

class TournamentChooserDelegate extends WatchUi.Menu2InputDelegate {

    function initialize() {
        Menu2InputDelegate.initialize();
    }

    //! Backing out of the chooser: the wearer will pick by hand.
    function onBack() as Void {
        var follower = getApp().tournamentFollower;
        follower._choosing = false;
        follower._declined = true;
        WatchUi.popView(WatchUi.SLIDE_DOWN);
    }

    function onSelect(item as WatchUi.MenuItem) as Void {
        var id = item.getId();
        var follower = getApp().tournamentFollower;
        follower._choosing = false;
        if (id == :all_matches) {
            WatchUi.popView(WatchUi.SLIDE_IMMEDIATE);
            follower.openChooser(true);
            return;
        }
        WatchUi.popView(WatchUi.SLIDE_DOWN);
        if (id instanceof String) {
            follower.switchTo(id as String);
        }
    }
}
