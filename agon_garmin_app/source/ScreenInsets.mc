import Toybox.Graphics;
import Toybox.Lang;
import Toybox.WatchUi;

//! Space taken by hardware that sits inside the screen's drawable area.
//! The Instinct family has a round sub-window in the top-right corner that
//! shows through the display: anything drawn there is hidden behind it.
module ScreenInsets {

    //! How far down from the top edge the sub-window reaches, or 0 on a
    //! watch without one.
    function topInset() as Number {
        if (!(WatchUi has :getSubscreen)) {
            return 0;
        }
        var subscreen = WatchUi.getSubscreen();
        if (subscreen == null) {
            return 0;
        }
        return (subscreen.y + subscreen.height).toNumber();
    }

    //! Horizontal centre of the strip to the left of the sub-window, for
    //! something small that should stay at the very top of the screen (the
    //! clock); `fallback` on a watch without a sub-window.
    function leftOfSubscreenCentreX(fallback as Number) as Number {
        if (!(WatchUi has :getSubscreen)) {
            return fallback;
        }
        var subscreen = WatchUi.getSubscreen();
        if (subscreen == null) {
            return fallback;
        }
        return (subscreen.x / 2).toNumber();
    }

    //! The sub-window's bounds ([x, y, width, height]), or null on a watch
    //! without one.
    function subscreenBounds() as Array<Number>? {
        if (!(WatchUi has :getSubscreen)) {
            return null;
        }
        var subscreen = WatchUi.getSubscreen();
        if (subscreen == null) {
            return null;
        }
        return [subscreen.x.toNumber(), subscreen.y.toNumber(), subscreen.width.toNumber(), subscreen.height.toNumber()];
    }

    //! Whether the heart-rate page is shown. Not on a watch with a
    //! sub-window: there heart rate goes in the sub-window on the stats
    //! page instead.
    function hasHeartRatePage() as Boolean {
        return subscreenBounds() == null;
    }
}
