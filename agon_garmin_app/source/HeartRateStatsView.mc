import Toybox.Lang;
import Toybox.WatchUi;
import Toybox.Graphics;
import Toybox.Activity;
import Toybox.Math;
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

        var iconW = (hrH * 3) / 10;
        var gap = 8;
        drawZoneArc(dc, info.currentHeartRate, zoneBounds());
        var hrText = heartRateLabel(info.currentHeartRate);
        var hrFont = fitFont(dc, hrText, w - iconW - gap, [Graphics.FONT_NUMBER_MILD, Graphics.FONT_SMALL]);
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
    //! the bottom of a round screen. The five zones sit edge to edge.
    const ARC_START_DEG = 220;
    const ARC_END_DEG = 320;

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

    //! How far through `zone` the heart rate is, 0.0 to 1.0.
    function zoneFraction(heartRate as Number, zone as Number, bounds as Array<Number>) as Float {
        var low = bounds[zone];
        var high = bounds[zone + 1];
        if (high <= low) {
            return 0.5;
        }
        var fraction = (heartRate - low).toFloat() / (high - low).toFloat();
        if (fraction < 0.0) {
            return 0.0;
        }
        if (fraction > 1.0) {
            return 1.0;
        }
        return fraction;
    }

    //! Five coloured segments flush against the bottom edge of the
    //! screen and touching each other. The current zone is twice as thick,
    //! growing inward from the edge, with a white line at the heart rate's
    //! position inside it. Rectangular screens get the same thing as
    //! straight bars.
    function drawZoneArc(dc as Dc, heartRate as Number?, bounds as Array<Number>?) as Void {
        var zone = currentZone(heartRate, bounds);
        var width = dc.getWidth();
        var height = dc.getHeight();
        var thin = height / 32 + 1;
        var thick = thin * 2;
        var segDeg = (ARC_END_DEG - ARC_START_DEG) / 5;
        var isRound = System.getDeviceSettings().screenShape != System.SCREEN_SHAPE_RECTANGLE;
        var cx = width / 2;
        var cy = height / 2;
        var outer = (width < height ? width : height) / 2;
        var i = 0;
        while (i < 5) {
            var pen = (i == zone) ? thick : thin;
            dc.setColor(ZONE_COLORS[i] as Number, Graphics.COLOR_TRANSPARENT);
            dc.setPenWidth(pen);
            if (isRound) {
                var from = ARC_START_DEG + i * segDeg;
                var to = from + segDeg;
                // The pen is centred on the radius, so inset by half of it
                // to keep every segment's outer edge on the screen edge.
                dc.drawArc(cx, cy, outer - pen / 2, Graphics.ARC_CLOCKWISE, to, from);
            } else {
                var barW = width / 5;
                dc.fillRectangle(i * barW, height - pen, barW, pen);
            }
            i += 1;
        }

        // Thin black gaps between neighbouring zones.
        dc.setColor(Graphics.COLOR_BLACK, Graphics.COLOR_TRANSPARENT);
        dc.setPenWidth(2);
        var innerR = outer - thick - 2;
        i = 1;
        while (i < 5) {
            if (isRound) {
                drawRadial(dc, cx, cy, ARC_START_DEG + i * segDeg, innerR, outer);
            } else {
                var gapX = i * (width / 5);
                dc.drawLine(gapX, height - thick - 2, gapX, height);
            }
            i += 1;
        }
        dc.setPenWidth(1);

        if (zone < 0) {
            return;
        }
        var fraction = zoneFraction(heartRate as Number, zone, bounds as Array<Number>);
        var markDeg = ARC_START_DEG + (zone + fraction) * segDeg;
        var markX = ((zone + fraction) * (width / 5)).toNumber();
        // Black outline first, then the white line on top of it.
        var layer = 0;
        while (layer < 2) {
            dc.setColor(layer == 0 ? Graphics.COLOR_BLACK : Graphics.COLOR_WHITE, Graphics.COLOR_TRANSPARENT);
            dc.setPenWidth(layer == 0 ? 7 : 3);
            if (isRound) {
                drawRadial(dc, cx, cy, markDeg, innerR, outer);
            } else {
                dc.drawLine(markX, height - thick - 2, markX, height);
            }
            layer += 1;
        }
        dc.setPenWidth(1);
    }

    //! A straight line along the radius at `deg` (counter-clockwise from
    //! 3 o'clock) from `innerR` to `outerR`.
    function drawRadial(dc as Dc, cx as Number, cy as Number, deg as Numeric, innerR as Number, outerR as Number) as Void {
        var angle = Math.toRadians(deg);
        dc.drawLine(
            cx + innerR * Math.cos(angle), cy - innerR * Math.sin(angle),
            cx + outerR * Math.cos(angle), cy - outerR * Math.sin(angle)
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
