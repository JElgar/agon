import Toybox.Lang;
import Toybox.WatchUi;
import Toybox.Graphics;
import Toybox.Activity;

//! The third match page: the same score header and half/total timers as
//! `ActivityStatsView`, with distance dropped so heart rate gets the whole
//! bottom half to itself, large and beside a heart icon. Only the stat
//! grid differs, so this reuses `ActivityStatsView`'s header, bounds, poll
//! timer and box drawing and overrides `drawStatGrid`.
class HeartRateStatsView extends ActivityStatsView {

    //! Share of the grid area taken by the half/total timer row; heart
    //! rate gets the rest.
    const TIMER_ROW_PERCENT = 45;

    function initialize() {
        ActivityStatsView.initialize();
    }

    function drawStatGrid(dc as Dc, x as Number, y as Number, w as Number, h as Number, info as Activity.Info) as Void {
        var halfW = w / 2;
        var rowH = (h * TIMER_ROW_PERCENT) / 100;
        var hrH = h - rowH;

        dc.setColor(Graphics.COLOR_DK_GRAY, Graphics.COLOR_TRANSPARENT);
        dc.drawLine(x, y + rowH, x + w, y + rowH);
        dc.drawLine(x + halfW, y, x + halfW, y + rowH);

        drawTimeBox(dc, x, y, halfW, rowH, "HALF", durationLabel(getApp().activityRecorder.currentHalfTimerTimeMs()));
        drawTimeBox(dc, x + halfW, y, w - halfW, rowH, "TOTAL", durationLabel(info.timerTime));

        var iconW = hrH / 3;
        var gap = 8;
        var hrText = heartRateLabel(info.currentHeartRate);
        var hrFont = fitFont(dc, hrText, w - iconW - gap, [Graphics.FONT_NUMBER_MEDIUM, Graphics.FONT_NUMBER_MILD, Graphics.FONT_SMALL]);
        var textW = dc.getTextWidthInPixels(hrText, hrFont);
        var hrY = y + rowH + hrH / 2;
        var startX = x + (w - (iconW + gap + textW)) / 2;
        drawHeart(dc, startX + iconW / 2, hrY, iconW);
        dc.setColor(Graphics.COLOR_WHITE, Graphics.COLOR_TRANSPARENT);
        dc.drawText(
            startX + iconW + gap, hrY, hrFont, hrText,
            Graphics.TEXT_JUSTIFY_LEFT | Graphics.TEXT_JUSTIFY_VCENTER
        );
    }

    //! A filled heart: two circles for the lobes and a triangle for the
    //! point, centred on (cx, cy) and about `size` pixels wide.
    function drawHeart(dc as Dc, cx as Number, cy as Number, size as Number) as Void {
        dc.setColor(Graphics.COLOR_RED, Graphics.COLOR_TRANSPARENT);
        var r = size / 4;
        dc.fillCircle(cx - r, cy - r / 2, r);
        dc.fillCircle(cx + r, cy - r / 2, r);
        dc.fillPolygon([[cx - 2 * r, cy - r / 2 + 1], [cx + 2 * r, cy - r / 2 + 1], [cx, cy + 2 * r]]);
    }
}

//! Same controls as `ActivityStatsDelegate`; this is the last page, so
//! next wraps round to the score screen and previous goes back to the
//! stats screen.
class HeartRateStatsDelegate extends WatchUi.BehaviorDelegate {

    function initialize() {
        BehaviorDelegate.initialize();
    }

    function onMenu() as Boolean {
        openMainMenu();
        return true;
    }

    function onSelect() as Boolean {
        openMainMenu();
        return true;
    }

    function onNextPage() as Boolean {
        WatchUi.switchToView(new agonView(), new agonDelegate(), WatchUi.SLIDE_UP);
        return true;
    }

    function onPreviousPage() as Boolean {
        WatchUi.switchToView(new ActivityStatsView(), new ActivityStatsDelegate(), WatchUi.SLIDE_DOWN);
        return true;
    }

    function onBack() as Boolean {
        return true;
    }
}
