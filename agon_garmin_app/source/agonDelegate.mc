import Toybox.Lang;
import Toybox.WatchUi;

class agonDelegate extends WatchUi.BehaviorDelegate {

    function initialize() {
        BehaviorDelegate.initialize();
    }

    function onMenu() as Boolean {
        openMainMenu();
        return true;
    }

    // Also open the menu on plain select — onMenu() alone depends on a
    // gesture (often a long-press) that isn't obvious/available on every
    // device or in the simulator, and this screen doesn't otherwise use
    // select for anything else. Several devices in this app's product
    // list (venu/vivoactive/venusq — touchscreen, no physical buttons)
    // have no button-based "menu" gesture at all, so this is the one way
    // in that's guaranteed to exist everywhere.
    function onSelect() as Boolean {
        openMainMenu();
        return true;
    }

    //! Down/up (or a swipe, on touchscreens) pages to the activity stats
    //! screen, the same gesture that cycles a native Garmin activity's
    //! data screens. Pages cycle score, stats, heart rate; previous from
    //! the score screen wraps round to the heart-rate page.
    //! `switchToView` keeps every page at the same depth in the view
    //! stack, so Back behaves identically on each.
    function onNextPage() as Boolean {
        WatchUi.switchToView(new ActivityStatsView(), new ActivityStatsDelegate(), WatchUi.SLIDE_UP);
        return true;
    }

    function onPreviousPage() as Boolean {
        if (!ScreenInsets.hasHeartRatePage()) {
            WatchUi.switchToView(new ActivityStatsView(), new ActivityStatsDelegate(), WatchUi.SLIDE_DOWN);
            return true;
        }
        WatchUi.switchToView(new HeartRateStatsView(), new HeartRateStatsDelegate(), WatchUi.SLIDE_DOWN);
        return true;
    }

    //! This is the app's root view (reached via switchToView, so nothing
    //! sits underneath it in the view stack) — left unoverridden, the
    //! default Back behavior pops it, and popping the last view exits the
    //! app, which silently saves/discards via agonApp.onStop's safety net.
    //! That would close this wearer's activity from a stray Back press;
    //! only the menu's explicit "End match" item should be able to do
    //! that (see EndMatchFlow.mc), so swallow Back here instead.
    function onBack() as Boolean {
        return true;
    }

}
