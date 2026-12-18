import Toybox.Activity;
import Toybox.Communications;
import Toybox.Lang;
import Toybox.Position;
import Toybox.Time;
import Toybox.Time.Gregorian;
import Toybox.Timer;

//! Samples heart rate, distance travelled and GPS position while the activity is
//! recording and posts them to `POST /matches/:id/metrics`.
//!
//! Samples are taken every `SAMPLE_INTERVAL_MS` and flushed in one batch per
//! metric every `SAMPLES_PER_BATCH` samples (5 minutes), through
//! `LiveApiClient.enqueueRequest` so they share its one-request-at-a-time
//! queue. A batch whose request fails is re-sent once; the server ignores a
//! batch it already has (same `started_at`), so a resend can't double count.
//!
//! GPS fixes carry Connect IQ's `Position.Info.accuracy` quality band (0-4),
//! which the server uses to decide whether a heat map is trustworthy; fixes
//! with no position or `QUALITY_NOT_AVAILABLE` are not sent.
//!
//! Distance sample values are the metres covered since the previous sample
//! (`elapsedDistance` is cumulative), which is the shape the backend sums.
class MetricUploader {

    const SAMPLE_INTERVAL_MS = 5000;
    const SAMPLES_PER_BATCH = 60;

    var _timer as Timer.Timer or Null;
    var _liveApi as LiveApiClient;
    //! When the first sample of the current batch was taken.
    var _batchStart as Time.Moment or Null;
    var _heartRate as Array;
    var _distance as Array;
    var _gps as Array;
    //! Cumulative distance at the previous sample, `null` before the first.
    var _lastDistanceM as Float or Null;
    //! Batches that failed once and are waiting for their one re-send:
    //! `{"match" => .., "metric" => .., "body" => ..}`.
    var _retries as Array;
    var _currentMetric as String or Null;
    var _currentBody as Dictionary or Null;

    function initialize(liveApi as LiveApiClient) {
        _liveApi = liveApi;
        _timer = null;
        _batchStart = null;
        _heartRate = [];
        _distance = [];
        _gps = [];
        _lastDistanceM = null;
        _retries = [];
        _currentMetric = null;
        _currentBody = null;
    }

    function start() as Void {
        if (_timer != null) {
            return;
        }
        _timer = new Timer.Timer();
        (_timer as Timer.Timer).start(method(:onSampleTick), SAMPLE_INTERVAL_MS, true);
    }

    //! Stop sampling and send whatever is left over.
    function stop() as Void {
        if (_timer != null) {
            (_timer as Timer.Timer).stop();
            _timer = null;
        }
        flush();
        _lastDistanceM = null;
    }

    function onSampleTick() as Void {
        var recorder = getApp().activityRecorder;
        if (!recorder.isRecording()) {
            // Paused (half-time): nothing to sample, and distance covered
            // while paused shouldn't count.
            _lastDistanceM = null;
            return;
        }
        var info = Activity.getActivityInfo();
        if (info == null) {
            return;
        }
        var now = Time.now();
        if (_batchStart == null) {
            _batchStart = now;
        }
        var offset = now.subtract(_batchStart as Time.Moment).value();

        var bpm = info.currentHeartRate;
        if (bpm != null) {
            _heartRate.add({ "offset_s" => offset, "bpm" => bpm });
        }

        var total = info.elapsedDistance;
        if (total != null) {
            var metres = total as Float;
            if (_lastDistanceM != null) {
                var delta = metres - (_lastDistanceM as Float);
                if (delta >= 0) {
                    _distance.add({ "offset_s" => offset, "metres" => delta });
                }
            }
            _lastDistanceM = metres;
        }

        var position = Position.getInfo();
        if (position != null && position.position != null
            && position.accuracy != Position.QUALITY_NOT_AVAILABLE) {
            var degrees = (position.position as Position.Location).toDegrees();
            _gps.add({
                "offset_s" => offset,
                "lat" => degrees[0],
                "lng" => degrees[1],
                "quality" => position.accuracy
            });
        }

        if (offset >= (SAMPLES_PER_BATCH - 1) * (SAMPLE_INTERVAL_MS / 1000)) {
            flush();
        }
    }

    function flush() as Void {
        var started = _batchStart;
        if (started == null) {
            return;
        }
        var startedIso = isoOf(started as Time.Moment);
        post("heart_rate", startedIso, _heartRate);
        post("distance", startedIso, _distance);
        post("gps", startedIso, _gps);
        _heartRate = [];
        _distance = [];
        _gps = [];
        _batchStart = null;
    }

    function post(metric as String, startedIso as String, samples as Array) as Void {
        if (samples.size() == 0) {
            return;
        }
        send(_liveApi._matchId, metric, { "metric" => metric, "started_at" => startedIso, "samples" => samples });
    }

    //! `matchId` is the match the samples were taken in, which is not
    //! necessarily the one open by the time a re-send happens.
    function send(matchId as String?, metric as String, body as Dictionary) as Void {
        if (matchId == null) {
            return;
        }
        var url = API_BASE_URL + "/matches/" + (matchId as String) + "/metrics";
        var options = {
            :method => Communications.HTTP_REQUEST_METHOD_POST,
            :headers => {
                "Authorization" => "Bearer " + DeviceAuth.getAccessToken(),
                "Content-Type" => Communications.REQUEST_CONTENT_TYPE_JSON
            },
            :responseType => Communications.HTTP_RESPONSE_CONTENT_TYPE_JSON
        };
        _retries = _retries.add({ "match" => matchId, "metric" => metric, "body" => body, "sent" => false });
        _liveApi.enqueueRequest(url, body, options, method(:onBatchResponse));
    }

    //! The queue runs requests in order, so the oldest entry in `_retries`
    //! is the one this response belongs to.
    function onBatchResponse(responseCode as Number, data as Dictionary or String or Null) as Void {
        if (_retries.size() == 0) {
            return;
        }
        var entry = _retries[0] as Dictionary;
        _retries = _retries.slice(1, null);
        // 204 on success. Anything else: one re-send, and only if this
        // wasn't already the re-send.
        var ok = responseCode >= 200 && responseCode < 300;
        if (!ok && !(entry.get("sent") as Boolean) && responseCode != 400 && responseCode != 404) {
            var body = entry.get("body") as Dictionary;
            send(entry.get("match") as String, entry.get("metric") as String, body);
            (_retries[_retries.size() - 1] as Dictionary).put("sent", true);
        }
    }

    function isoOf(moment as Time.Moment) as String {
        var info = Gregorian.utcInfo(moment, Time.FORMAT_SHORT);
        return Lang.format(
            "$1$-$2$-$3$T$4$:$5$:$6$Z",
            [
                info.year.format("%04d"),
                info.month.format("%02d"),
                info.day.format("%02d"),
                info.hour.format("%02d"),
                info.min.format("%02d"),
                info.sec.format("%02d")
            ]
        );
    }
}
