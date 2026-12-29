//! Preview crawlers skip client-side JavaScript, so nginx routes them here
//! for server-rendered Open Graph tags. A meta refresh sends visitors to the SPA.
//! Use `/api/share/...` to inspect previews directly. These routes are public,
//! with only the URL token or ID available to identify the resource.

use agon_services_core::dao::{
    self, match_ops::effective_max_players, records::InvitationContextRecord,
};
use poem::{
    IntoResponse, Route, get, handler,
    web::{Data, Html, Path},
};

use crate::hydrate::hydrate_match;
use crate::media::sign_match_headers;
use crate::membership::Member;
use crate::models::{Match, MatchSide};
use crate::{assets::Assets, mapping};

/// SPA redirect base from `AGON_UI_URL`, defaulting to the local Vite server.
#[derive(Clone)]
pub struct UiBaseUrl(pub String);

pub fn routes() -> Route {
    Route::new()
        .at("/matches/:match_id", get(share_match))
        .at("/teams/:team_id", get(share_team))
        .at("/invite/:token", get(share_invite))
        .at("/join/:token", get(share_join))
        // Anything else (the home page, /feed, /profile, /users/:id, ...) —
        // a static, named/param route always outranks a catch-all in poem's
        // router regardless of registration order, so this only ever
        // catches requests none of the routes above matched. Renders the
        // generic Agon card rather than a 404: nginx's crawler-vs-asset `if`
        // (see nginx.conf) only screens out *existing files*, not unknown
        // app routes, so this is the backstop that keeps every crawler
        // request landing on a real (if plain) preview instead of an error.
        .at("/*path", get(share_fallback))
}

struct PreviewCard {
    /// The real SPA URL a human visitor is bounced on to.
    target_url: String,
    title: String,
    description: String,
    /// Absolute image URL. `render` falls back to the app icon when `None`.
    image_url: Option<String>,
}

#[handler]
async fn share_match(
    Data(dao): Data<&dao::Dao>,
    Data(assets): Data<&Assets>,
    Data(UiBaseUrl(ui_base_url)): Data<&UiBaseUrl>,
    Path(match_id): Path<String>,
) -> impl IntoResponse {
    let target_url = format!("{ui_base_url}/matches/{match_id}");
    let card = match match_card(dao, assets, &match_id, &target_url).await {
        Some(card) => card,
        None => not_found_card(target_url),
    };
    Html(render(&card, ui_base_url))
}

#[handler]
async fn share_team(
    Data(dao): Data<&dao::Dao>,
    Data(UiBaseUrl(ui_base_url)): Data<&UiBaseUrl>,
    Path(team_id): Path<String>,
) -> impl IntoResponse {
    let target_url = format!("{ui_base_url}/teams/{team_id}");
    let card = match team_card(dao, &team_id, &target_url).await {
        Some(card) => card,
        None => not_found_card(target_url),
    };
    Html(render(&card, ui_base_url))
}

#[handler]
async fn share_invite(
    Data(dao): Data<&dao::Dao>,
    Data(assets): Data<&Assets>,
    Data(UiBaseUrl(ui_base_url)): Data<&UiBaseUrl>,
    Path(token): Path<String>,
) -> impl IntoResponse {
    let target_url = format!("{ui_base_url}/invite/{token}");
    let card = match invite_card(dao, assets, &token, &target_url).await {
        Some(card) => card,
        None => not_found_card(target_url),
    };
    Html(render(&card, ui_base_url))
}

#[handler]
async fn share_join(
    Data(dao): Data<&dao::Dao>,
    Data(assets): Data<&Assets>,
    Data(UiBaseUrl(ui_base_url)): Data<&UiBaseUrl>,
    Path(token): Path<String>,
) -> impl IntoResponse {
    let target_url = format!("{ui_base_url}/join/{token}");
    let card = match join_card(dao, assets, &token, &target_url).await {
        Some(card) => card,
        None => not_found_card(target_url),
    };
    Html(render(&card, ui_base_url))
}

/// Valid app routes without a dedicated preview get a neutral card.
#[handler]
async fn share_fallback(
    Data(UiBaseUrl(ui_base_url)): Data<&UiBaseUrl>,
    Path(path): Path<String>,
) -> impl IntoResponse {
    let target_url = format!("{ui_base_url}/{path}");
    Html(render(&generic_card(target_url), ui_base_url))
}

async fn match_card(
    dao: &dao::Dao,
    assets: &Assets,
    match_id: &str,
    target_url: &str,
) -> Option<PreviewCard> {
    let agg = dao.get_match(match_id).await.ok()??;
    let raw = mapping::match_from_records(
        &agg.match_,
        &agg.sides,
        &agg.players,
        false,
        &std::collections::HashMap::new(),
    );
    let mut m = hydrate_match(dao, raw).await.ok()?;
    sign_match_headers(assets, &mut m);
    Some(PreviewCard {
        target_url: target_url.to_string(),
        title: match_title(&m),
        description: match_blurb(&m),
        image_url: m.header_photos.first().map(|p| p.image_url.clone()),
    })
}

async fn invite_card(
    dao: &dao::Dao,
    assets: &Assets,
    token: &str,
    target_url: &str,
) -> Option<PreviewCard> {
    let rec = dao.get_invitation_by_token(token).await.ok()??;
    match &rec.context {
        InvitationContextRecord::Match { match_id, .. } => {
            let agg = dao.get_match(match_id).await.ok()??;
            let raw = mapping::match_from_records(
                &agg.match_,
                &agg.sides,
                &agg.players,
                false,
                &std::collections::HashMap::new(),
            );
            let mut m = hydrate_match(dao, raw).await.ok()?;
            sign_match_headers(assets, &mut m);

            let side_name = player_for_invitation(&m, &rec.id).and_then(|p| {
                p.side_id
                    .as_deref()
                    .and_then(|sid| m.sides.iter().find(|s| s.id == sid))
                    .and_then(side_display_name)
            });
            let spots = spots_left(&agg.sides, agg.match_.total_player_count);

            let mut lines = vec![match side_name {
                Some(name) => format!("You're invited to play for {name}."),
                None => "You're invited to play.".to_string(),
            }];
            if let Some(spots_line) = spots_left_line(spots) {
                lines.push(spots_line);
            }
            lines.push(match_blurb(&m));

            Some(PreviewCard {
                target_url: target_url.to_string(),
                title: match_title(&m),
                description: lines.join(" "),
                image_url: m.header_photos.first().map(|p| p.image_url.clone()),
            })
        }
        InvitationContextRecord::Tournament {
            tournament_name, ..
        } => Some(PreviewCard {
            target_url: target_url.to_string(),
            title: format!("Enter {tournament_name}"),
            description: format!("You're invited to enter {tournament_name} on Agon."),
            image_url: None,
        }),
        InvitationContextRecord::Team { team_id, team_name } => {
            let logo = dao
                .get_team(team_id)
                .await
                .ok()
                .flatten()
                .and_then(|t| t.team.logo_url);
            Some(PreviewCard {
                target_url: target_url.to_string(),
                title: format!("Join {team_name}"),
                description: format!("You're invited to join {team_name} on Agon."),
                image_url: logo,
            })
        }
    }
}

async fn team_card(dao: &dao::Dao, team_id: &str, target_url: &str) -> Option<PreviewCard> {
    let agg = dao.get_team(team_id).await.ok()??;
    let member_count = agg.members.len();
    let mut lines = vec![format!(
        "{member_count} member{} on Agon.",
        if member_count == 1 { "" } else { "s" }
    )];
    if agg.team.follower_count > 0 {
        lines.push(format!(
            "{} follower{}.",
            agg.team.follower_count,
            if agg.team.follower_count == 1 {
                ""
            } else {
                "s"
            }
        ));
    }
    Some(PreviewCard {
        target_url: target_url.to_string(),
        title: agg.team.name,
        description: lines.join(" "),
        image_url: agg.team.logo_url,
    })
}

async fn join_card(
    dao: &dao::Dao,
    assets: &Assets,
    token: &str,
    target_url: &str,
) -> Option<PreviewCard> {
    let link = dao.get_join_link_by_token(token).await.ok()??;
    if link.revoked_at.is_some() {
        return None;
    }
    let InvitationContextRecord::Match { match_id, .. } = &link.context else {
        return None;
    };
    let agg = dao.get_match(match_id).await.ok()??;
    let raw = mapping::match_from_records(
        &agg.match_,
        &agg.sides,
        &agg.players,
        false,
        &std::collections::HashMap::new(),
    );
    let mut m = hydrate_match(dao, raw).await.ok()?;
    sign_match_headers(assets, &mut m);

    // A scope naming exactly one side auto-assigns it (mirroring
    // `JoinMatchPage`'s own `forcedSideId`) — worth calling out by name;
    // anything else (any side, or a pick among several) isn't specific
    // enough to mention.
    let forced_side_name = match link.scope.side_ids.as_deref() {
        Some([only]) => m
            .sides
            .iter()
            .find(|s| &s.id == only)
            .and_then(side_display_name),
        _ => None,
    };
    let spots = spots_left(&agg.sides, agg.match_.total_player_count);

    let mut lines = vec![match forced_side_name {
        Some(name) => format!("Join {name} for this game."),
        None => "Join this game.".to_string(),
    }];
    if let Some(spots_line) = spots_left_line(spots) {
        lines.push(spots_line);
    }
    lines.push(match_blurb(&m));

    Some(PreviewCard {
        target_url: target_url.to_string(),
        title: match_title(&m),
        description: lines.join(" "),
        image_url: m.header_photos.first().map(|p| p.image_url.clone()),
    })
}

/// Match invitation context omits the side ID. Find it on the roster by invitation ID.
fn player_for_invitation<'a>(
    m: &'a Match,
    invitation_id: &str,
) -> Option<&'a crate::models::MatchPlayer> {
    m.players.iter().find(|p| {
        let invitation = match &p.member {
            Member::User(u) => u.invitation.as_ref(),
            Member::External(e) => e.invitation.as_ref(),
        };
        invitation.is_some_and(|i| i.id == invitation_id)
    })
}

/// Uncapped matches omit the remaining spot count.
fn spots_left(sides: &[dao::records::MatchSideRecord], total_player_count: u64) -> Option<u32> {
    effective_max_players(sides).map(|max| max.saturating_sub(total_player_count as u32))
}

fn spots_left_line(spots: Option<u32>) -> Option<String> {
    spots.map(|n| match n {
        0 => "This game is full.".to_string(),
        1 => "1 spot left.".to_string(),
        n => format!("{n} spots left."),
    })
}

/// Keep the side name fallback order consistent with the apps.
fn side_display_name(side: &MatchSide) -> Option<String> {
    let players = (side.team_id.is_none() && mapping::has_roster_identity(side.max_players))
        .then(|| {
            mapping::roster_identity_name(
                side.roster_preview
                    .iter()
                    .flatten()
                    .map(|p| p.name.as_str()),
            )
        })
        .flatten();
    if players.is_some() {
        return players;
    }
    if let Some(name) = &side.name {
        return Some(name.clone());
    }
    if let Some(team) = &side.team_name {
        return Some(team.clone());
    }
    side.team_id.is_some().then(|| "Deleted team".to_string())
}

/// Fall back to the match name when fewer than two sides have names.
fn match_title(m: &Match) -> String {
    let names: Vec<String> = m.sides.iter().filter_map(side_display_name).collect();
    if names.len() >= 2 {
        names.join(" vs ")
    } else {
        m.name.clone()
    }
}

fn match_blurb(m: &Match) -> String {
    let when = m.starts_at.format("%a %-d %b, %H:%M UTC");
    let heading = format!("{} · {when}", mapping::match_type_label(&m.match_type));
    let description = m.description.trim();
    if description.is_empty() {
        heading
    } else {
        format!("{heading} — {description}")
    }
}

/// Reserve this card for invalid or expired links on recognized routes.
fn not_found_card(target_url: String) -> PreviewCard {
    PreviewCard {
        target_url,
        title: "Agon".to_string(),
        description: "This link is invalid or has expired.".to_string(),
        image_url: None,
    }
}

/// Neutral preview for routes without a dedicated card.
fn generic_card(target_url: String) -> PreviewCard {
    PreviewCard {
        target_url,
        title: "Agon".to_string(),
        description: "Organize matches, invite players, track the score.".to_string(),
        image_url: None,
    }
}

/// Escape user content for HTML text and double-quoted attributes.
fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

fn render(card: &PreviewCard, ui_base_url: &str) -> String {
    let title = escape_html(&card.title);
    let description = escape_html(&card.description);
    let target = escape_html(&card.target_url);
    let default_image = format!("{ui_base_url}/pwa-512x512.png");
    let image = escape_html(card.image_url.as_deref().unwrap_or(&default_image));

    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>{title}</title>
<meta name="description" content="{description}">
<meta property="og:type" content="website">
<meta property="og:site_name" content="Agon">
<meta property="og:title" content="{title}">
<meta property="og:description" content="{description}">
<meta property="og:image" content="{image}">
<meta property="og:url" content="{target}">
<meta name="twitter:card" content="summary_large_image">
<meta name="twitter:title" content="{title}">
<meta name="twitter:description" content="{description}">
<meta name="twitter:image" content="{image}">
<meta http-equiv="refresh" content="0; url={target}">
</head>
<body>
<p>Redirecting to Agon&hellip; <a href="{target}">Continue</a></p>
</body>
</html>"#
    )
}
