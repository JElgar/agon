//! Live-scoring event vocabulary: a per-sport, per-kind discriminated union
//! appended to a match's event log while it's being scored ball-by-ball (or
//! goal-by-goal, card-by-card, ...) in real time — possibly in batches, from a
//! device catching up after being offline.
//!
//! This is the write-side vocabulary. Each sport's event type and the fold
//! from events to its `Score` are part of its `Sport` impl in
//! `crate::sports::<sport>`; this file only holds the `LiveEventInput` union
//! generated from them, plus the sport-agnostic envelope types around it.
//! There's no separate "live" read shape: `GET /matches/:id/score` serves
//! the same `Score` whether the match is still being scored or long finished,
//! live or confirmed (see `Score`'s doc comment in `models/scores.rs`).
//!
//! Corrections are restricted to undoing the most recently recorded event —
//! `DELETE /matches/:id/live/events/:seq` only succeeds when `seq` is the
//! current tip. An arbitrary-position edit would need real conflict
//! resolution to reconcile against a device's own offline queue; undoing
//! only the tip doesn't (see the DELETE handler's doc comment).

use poem_openapi::{Object, Union};

/// Builds `LiveEventInput` from the sport registry (`agon_services_core::for_each_sport!`).
macro_rules! define_live_event_input {
    (
        modeled: [$( $variant:ident { tag: $tag:literal, key: $key:ident } ),+ $(,)?],
        generic: [$( $gvariant:ident { tag: $gtag:literal, key: $gkey:ident, label: $glabel:literal } ),* $(,)?] $(,)?
    ) => {
        /// A single live-scoring event, sport-first discriminated so a new sport is a
        /// new variant without touching existing ones — same pattern as `Score`. See
        /// `football`/`cricket` for the per-kind union nested inside each variant.
        #[derive(Union)]
        #[oai(one_of, discriminator_name = "sport")]
        pub enum LiveEventInput {
            $( $variant(<agon_services_core::sports::$key::$variant as crate::sports::Sport>::LiveEvent), )+
        }
    };
}
agon_services_core::for_each_sport!(define_live_event_input);

/// One event to append, before the server has assigned it a `seq`.
#[derive(Object)]
pub struct NewLiveEventInput {
    /// When this actually happened on the recording device — may be well
    /// before the server receives it, if the device was offline.
    pub occurred_at: chrono::DateTime<chrono::Utc>,
    /// The device's own unique id for this event, returned on `LiveEvent`. A
    /// device whose append got no reply finds out whether it was recorded by
    /// looking for this id in the log, instead of sending the event twice.
    #[oai(validator(min_length = 1, max_length = 64))]
    pub client_id: Option<String>,
    pub event: LiveEventInput,
}

/// A batch append: up to `MAX_EVENTS_PER_BATCH` events, appended atomically,
/// so a device with an offline backlog can catch up in one call per chunk.
#[derive(Object)]
pub struct AppendLiveEventsInput {
    /// The seq this device last saw for this match (0 if it has never synced
    /// this match's log). Must match the server's current tip or the whole
    /// batch is rejected as a conflict, rather than silently reordering or
    /// duplicating events. On conflict, the caller fetches the log since its
    /// old tip and diffs it against what it was about to send: identical
    /// content means its own (already-applied) submission just lost its
    /// response, so those events are dropped from the retry; a mismatch is a
    /// real conflict (another device, a genuine double-entry) for the caller
    /// to resolve before resubmitting whatever's left.
    pub expected_last_seq: u32,
    pub events: Vec<NewLiveEventInput>,
}

/// One event as read back from the log: the input fields plus what the
/// server assigned on append.
#[derive(Object)]
pub struct LiveEvent {
    pub seq: u32,
    pub recorded_by_user_id: String,
    pub occurred_at: chrono::DateTime<chrono::Utc>,
    pub recorded_at: chrono::DateTime<chrono::Utc>,
    /// The id the recording device gave the event, if it sent one.
    pub client_id: Option<String>,
    pub event: LiveEventInput,
}

/// A `Score` plus the log position it reflects, so a client can tell whether
/// its own queued-but-unsynced events are already applied. Returned by every
/// endpoint that touches the live event log (append, delete) —
/// `GET /matches/:id/score` itself doesn't need this wrapper, since a plain
/// read has no "position I was expecting" to compare against.
#[derive(Object)]
pub struct LiveScoreSnapshot {
    pub last_seq: u32,
    pub score: crate::models::Score,
}

#[cfg(test)]
mod tests {
    use super::*;
    use agon_core::football::{CardColor, CardEvent};
    use poem_openapi::types::{ParseFromJSON, ToJSON};

    /// The outer (`sport`) and inner (`kind`) unions must serialize as one
    /// flat JSON object carrying both discriminators, and must round-trip —
    /// this is the load-bearing assumption behind nesting a `Union` inside
    /// another `Union`'s variant.
    #[test]
    fn nested_union_serializes_flat_and_round_trips() {
        let event = LiveEventInput::Football(agon_core::football::LiveEvent::Card(CardEvent {
            side_id: "side_a".into(),
            player_id: "p1".into(),
            color: CardColor::Yellow,
            minute: Some(58),
            occurred_at: None,
        }));

        let json = event.to_json().expect("serializes");
        let obj = json.as_object().expect("flat object, not a wrapper");
        // Variant names are the discriminator values as-is (no rename_all is
        // set), matching the existing `Score` union.
        assert_eq!(obj.get("sport").and_then(|v| v.as_str()), Some("Football"));
        assert_eq!(obj.get("kind").and_then(|v| v.as_str()), Some("Card"));
        assert_eq!(obj.get("side_id").and_then(|v| v.as_str()), Some("side_a"));

        let parsed = match LiveEventInput::parse_from_json(Some(json)) {
            Ok(v) => v,
            Err(_) => panic!("failed to parse back"),
        };
        match parsed {
            LiveEventInput::Football(agon_core::football::LiveEvent::Card(c)) => {
                assert_eq!(c.player_id, "p1");
                assert_eq!(c.minute, Some(58));
            }
            _ => panic!("wrong variant"),
        }
    }

    /// `NetballFoulEvent::foul_kind` must survive serialization distinctly
    /// from `NetballLiveEvent`'s own `kind` discriminator (`Goal`/`Foul`/
    /// `Period`) once the two are flattened onto the same JSON object —
    /// regression test for exactly this collision, which previously silently
    /// dropped the foul's own kind (a naming clash, `NetballFoulEvent` field
    /// also called `kind`, that `NetballGoalEvent`/`NetballPeriodEvent` don't
    /// have — see `NetballFoulEvent::foul_kind`'s doc comment).
    #[test]
    fn netball_foul_kind_does_not_collide_with_the_outer_discriminator() {
        use crate::sports::netball::{NetballFoulEvent, NetballFoulKind, NetballLiveEvent};

        let event = LiveEventInput::Netball(NetballLiveEvent::Foul(NetballFoulEvent {
            side_id: "side_a".into(),
            player_id: Some("p1".into()),
            foul_kind: NetballFoulKind::Contact,
            minute: Some(10),
            occurred_at: None,
        }));

        let json = event.to_json().expect("serializes");
        let obj = json.as_object().expect("flat object, not a wrapper");
        assert_eq!(obj.get("sport").and_then(|v| v.as_str()), Some("Netball"));
        // The outer union's own discriminator.
        assert_eq!(obj.get("kind").and_then(|v| v.as_str()), Some("Foul"));
        // The foul's own kind, under its own (non-colliding) key.
        assert_eq!(
            obj.get("foul_kind").and_then(|v| v.as_str()),
            Some("contact")
        );

        let parsed = match LiveEventInput::parse_from_json(Some(json)) {
            Ok(v) => v,
            Err(_) => panic!("failed to parse back"),
        };
        match parsed {
            LiveEventInput::Netball(NetballLiveEvent::Foul(fo)) => {
                assert!(matches!(fo.foul_kind, NetballFoulKind::Contact));
                assert_eq!(fo.player_id.as_deref(), Some("p1"));
            }
            _ => panic!("wrong variant"),
        }
    }
}
