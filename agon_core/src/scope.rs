//! The scopes a credential can hold, shared by the API (which enforces them
//! per endpoint) and the clients that show them (the consent screen).
//!
//! A scope is a typed [`Scope`] with its wire name and the text people see in
//! [`ScopeInfo`], so an endpoint names a variant rather than a string and the
//! description lives in one place.

use serde::{Deserialize, Serialize};

/// Something a credential is allowed to do. Paired devices hold
/// [`Scope::LiveScoring`]; a third-party app holds the scopes the user
/// approved for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Scope {
    #[serde(rename = "matches:read")]
    MatchesRead,
    #[serde(rename = "matches:write")]
    MatchesWrite,
    #[serde(rename = "live_scoring")]
    LiveScoring,
}

/// What a scope is called and how it is described to the person approving it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi))]
pub struct ScopeInfo {
    /// The wire name, as it appears in a token's `scope` claim.
    pub name: &'static str,
    /// A short phrase for a consent screen: what the app will be able to do.
    pub label: &'static str,
    /// A longer explanation.
    pub description: &'static str,
}

impl Scope {
    /// Every scope, in the order a consent screen lists them.
    pub const ALL: [Scope; 3] = [Scope::MatchesRead, Scope::MatchesWrite, Scope::LiveScoring];

    /// The wire name, as in a token's `scope` claim.
    pub const fn as_str(self) -> &'static str {
        self.info().name
    }

    /// The scope with this wire name, if Agon defines one.
    pub fn parse(name: &str) -> Option<Scope> {
        Scope::ALL.into_iter().find(|s| s.as_str() == name)
    }

    pub const fn info(self) -> ScopeInfo {
        match self {
            Scope::MatchesRead => ScopeInfo {
                name: "matches:read",
                label: "View matches you can see",
                description: "Read the details of any match you can see in Agon.",
            },
            Scope::MatchesWrite => ScopeInfo {
                name: "matches:write",
                label: "Create matches for you",
                description: "Create matches with you as the organiser.",
            },
            Scope::LiveScoring => ScopeInfo {
                name: "live_scoring",
                label: "Record live scores for your matches",
                description: "Start and score matches you organise or play in, and read their details.",
            },
        }
    }
}

/// The metadata of every scope, for rendering.
pub fn all_scopes() -> Vec<ScopeInfo> {
    Scope::ALL.iter().map(|s| s.info()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_names_round_trip() {
        for scope in Scope::ALL {
            assert_eq!(Scope::parse(scope.as_str()), Some(scope));
            let json = serde_json::to_string(&scope).unwrap();
            assert_eq!(json, format!("\"{}\"", scope.as_str()));
        }
        assert_eq!(Scope::parse("openid"), None);
    }

    #[test]
    fn every_scope_is_described() {
        for info in all_scopes() {
            assert!(!info.label.is_empty() && !info.description.is_empty());
        }
    }
}
