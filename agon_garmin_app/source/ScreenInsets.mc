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
}
