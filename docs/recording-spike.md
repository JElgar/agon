# Match recording spike

`agon_ui/public/recording-spike.html` is a throwaway, self-contained page for
checking whether a phone's browser can record a whole match. It is served at
`/recording-spike.html` and is not linked from the app.

It draws the camera onto a canvas with a ticking fake score, records the canvas
(`captureStream` + `MediaRecorder`, mp4 where supported, else webm) and saves
every chunk to IndexedDB as it arrives. If the tab is killed, reopening the page
offers the recovered chunks as a download. It also logs visibility changes,
page freeze/resume, track `ended`/`mute` events, recorder errors, wake-lock
state, battery, storage use, and the largest gaps between frames and chunks.

## How to run it

1. Open `/recording-spike.html` on the phone (Safari on iOS, Chrome on Android).
2. Start recording at 720p/30, back camera, wake lock on.
3. Play out a 60-90 minute match's worth of time, trying each of: screen auto-lock
   (wake lock on and off), switching to another app for a few minutes, a phone
   call or notification, low battery, and an hour with the screen left on.
4. Stop, tap "Copy report", download the file and check it plays with the
   overlay and audio all the way through.

## Questions it answers

- Does the recorder keep running when the screen locks or the app is switched away?
- Does the wake lock keep the screen on, and is it re-acquired after returning?
- Are chunks written to IndexedDB steadily, and does storage headroom hold?
- If the tab is killed, how much of the recording is recovered?

## Checked so far

Headless Chromium with a fake camera: records 14s to 3 mp4 chunks, all stored in
IndexedDB, no write errors. This only proves the page works; it says nothing
about real phones, which still need running by hand.
