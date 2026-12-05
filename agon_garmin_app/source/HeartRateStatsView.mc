import Toybox.Lang;
import Toybox.WatchUi;
import Toybox.Graphics;
import Toybox.Activity;
import Toybox.System;
import Toybox.UserProfile;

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

        var iconW = (hrH * 2) / 5;
        var gap = 8;
        drawZoneArc(dc, currentZone(info.currentHeartRate, zoneBounds()));
        var hrText = heartRateLabel(info.currentHeartRate);
        var hrFont = fitFont(dc, hrText, w - iconW - gap, [Graphics.FONT_NUMBER_HOT, Graphics.FONT_NUMBER_MEDIUM, Graphics.FONT_NUMBER_MILD, Graphics.FONT_SMALL]);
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

    //! Zone colours, lowest to highest: grey, blue, green, orange, red —
    //! the same scheme as a native Garmin activity's heart-rate gauge.
    const ZONE_COLORS = [
        Graphics.COLOR_LT_GRAY,
        Graphics.COLOR_BLUE,
        Graphics.COLOR_GREEN,
        Graphics.COLOR_ORANGE,
        Graphics.COLOR_RED
    ];

    //! Degrees (counter-clockwise from 3 o'clock) the zone arc spans along
    //! the bottom of a round screen, and the gap left between zones.
    const ARC_START_DEG = 225;
    const ARC_END_DEG = 315;
    const ARC_GAP_DEG = 4;

    //! The user's heart-rate zone boundaries (bpm, six values: bottom of
    //! zone 1 up to max), or null if the watch has none.
    function zoneBounds() as Array<Number>? {
        return UserProfile.getHeartRateZones(UserProfile.HR_ZONE_SPORT_GENERIC);
    }

    //! 0-4 for the zone `heartRate` falls in (clamped to the ends), or -1
    //! with no reading or no zones.
    function currentZone(heartRate as Number?, bounds as Array<Number>?) as Number {
        if (heartRate == null || bounds == null || bounds.size() < 6) {
            return -1;
        }
        var zone = 0;
        var i = 1;
        while (i < 5) {
            if ((heartRate as Number) >= bounds[i]) {
                zone = i;
            }
            i += 1;
        }
        return zone;
    }

    //! Five coloured segments along the bottom bezel, the current zone
    //! thick and bright and the rest thin, like a native gauge. Rectangular
    //! screens get the same thing as straight bars along the bottom.
    function drawZoneArc(dc as Dc, zone as Number) as Void {
        var width = dc.getWidth();
        var height = dc.getHeight();
        var thin = height / 40 + 1;
        var thick = thin * 2;
        var segDeg = (ARC_END_DEG - ARC_START_DEG) / 5;
        var isRound = System.getDeviceSettings().screenShape != System.SCREEN_SHAPE_RECTANGLE;
        var i = 0;
        while (i < 5) {
            dc.setColor(ZONE_COLORS[i] as Number, Graphics.COLOR_TRANSPARENT);
            dc.setPenWidth(i == zone ? thick : thin);
            if (isRound) {
                var radius = (width < height ? width : height) / 2 - height / 12;
                var from = ARC_START_DEG + i * segDeg + ARC_GAP_DEG / 2;
                var to = ARC_START_DEG + (i + 1) * segDeg - ARC_GAP_DEG / 2;
                // drawArc goes counter-clockwise from `from` to `to`, so
                // pass the larger angle first to sweep the short way
                // along the bottom (clockwise on screen).
                dc.drawArc(width / 2, height / 2, radius, Graphics.ARC_CLOCKWISE, to, from);
            } else {
                var barW = (width * 6 / 10) / 5;
                var startX = (width - barW * 5) / 2;
                var y = height - height / 14;
                dc.drawLine(startX + i * barW + 1, y, startX + (i + 1) * barW - 1, y);
            }
            i += 1;
        }
        dc.setPenWidth(1);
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
