//! The action tag a fanned-out message carries.
//!
//! The main consumer no longer runs any handler itself: for every stream
//! event it fans the same envelope out into one message per [`Action`] that applies to it on
//! the shared `agon-actions` queue (see `action_consumer`), so a failure in
//! one handler only redelivers that handler's own message — never its
//! neighbours'. OpenSearch sync is one of these actions like any other
//! (dispatched via `handlers::opensearch::target_for` — see
//! `opensearch_sync`), sharing the same queue and retry settings as the rest
//! rather than needing a queue of its own — see docs/opensearch.md.

use serde::{Deserialize, Serialize};

use crate::event::{ChangeEvent, Envelope};
use crate::handlers;

/// One of the inline handlers that used to all run, in sequence, inside a
/// single `handlers::route` call for one event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Notify,
    Push,
    Stats,
    Tournament,
    Rating,
    OpenSearchSync,
}

impl Action {
    /// Every action; an event is fanned out only to those whose `applies` accepts it.
    pub const ALL: [Action; 6] = [
        Action::Notify,
        Action::Push,
        Action::Stats,
        Action::Tournament,
        Action::Rating,
        Action::OpenSearchSync,
    ];
}

impl Action {
    /// Whether `ev` could be of interest to this action. Used to fan an event
    /// out only to the actions that apply. Each handler still re-checks the
    /// event itself, so a predicate that is too broad only costs a no-op
    /// message; one that is too narrow would silently drop work.
    pub fn applies(self, ev: &ChangeEvent) -> bool {
        match self {
            Action::Notify => handlers::notify::applies(ev),
            Action::Push => handlers::push::applies(ev),
            Action::Stats => handlers::stats::applies(ev),
            Action::Tournament => handlers::tournament::applies(ev),
            Action::Rating => handlers::rating::applies(ev),
            Action::OpenSearchSync => handlers::opensearch::target_for(ev).is_some(),
        }
    }
}

/// The message body sent to `agon-actions`: the same envelope the main events
/// queue carries, tagged with which single handler should run it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionMessage {
    pub action: Action,
    pub envelope: Envelope,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::ChangeKind;

    #[test]
    fn action_message_round_trips_through_json() {
        let msg = ActionMessage {
            action: Action::Notify,
            envelope: Envelope {
                event: ChangeKind::Modify,
                pk: "MATCH#m1".into(),
                sk: "#META".into(),
                old_image: None,
                new_image: None,
            },
        };
        let body = serde_json::to_string(&msg).unwrap();
        let parsed: ActionMessage = serde_json::from_str(&body).unwrap();
        assert_eq!(parsed.action, Action::Notify);
        assert_eq!(parsed.envelope.pk, "MATCH#m1");
    }

    fn actions_for(kind: ChangeKind, pk: &str, sk: &str) -> Vec<Action> {
        let ev = ChangeEvent::from_envelope(&Envelope {
            event: kind,
            pk: pk.into(),
            sk: sk.into(),
            old_image: None,
            new_image: None,
        })
        .unwrap();
        Action::ALL.into_iter().filter(|a| a.applies(&ev)).collect()
    }

    #[test]
    fn a_match_like_only_concerns_notify() {
        assert_eq!(
            actions_for(ChangeKind::Insert, "MATCH#m1", "LIKE#u1"),
            vec![Action::Notify]
        );
    }

    #[test]
    fn a_new_user_notification_only_concerns_push() {
        assert_eq!(
            actions_for(ChangeKind::Insert, "USER#u1", "NOTIF#n1"),
            vec![Action::Push]
        );
    }

    #[test]
    fn a_removed_match_meta_concerns_no_match_handler() {
        let got = actions_for(ChangeKind::Remove, "MATCH#m1", "#META");
        for a in [Action::Stats, Action::Tournament, Action::Rating] {
            assert!(!got.contains(&a), "{a:?}");
        }
    }

    #[test]
    fn a_match_meta_write_concerns_the_match_handlers() {
        let got = actions_for(ChangeKind::Modify, "MATCH#m1", "#META");
        for a in [
            Action::Notify,
            Action::Stats,
            Action::Tournament,
            Action::Rating,
        ] {
            assert!(got.contains(&a), "{a:?}");
        }
    }

    #[test]
    fn an_unrelated_item_concerns_nothing() {
        assert!(actions_for(ChangeKind::Insert, "USER#u1", "DEVICE#t1").is_empty());
    }
}
