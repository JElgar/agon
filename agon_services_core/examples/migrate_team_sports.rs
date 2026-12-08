//! One-off migration: put every sport each team has played on its
//! `TeamRecord.sports`. The worker keeps this up to date from now on (it
//! appends a match's sport to its teams whenever the match is written), so
//! this only fills in teams whose matches were all written before that, and
//! needs to run once per environment.
//!
//! **Lives on the `claude/team-sports-migration` branch only, never on
//! `main`.** Run it from a checkout of that branch:
//!
//! ```text
//! # DynamoDB Local (endpoint override, no confirmation needed)
//! AWS_ENDPOINT_URL=http://localhost:8002 AWS_REGION=eu-west-1 AWS_ACCESS_KEY_ID=local \
//!   AWS_SECRET_ACCESS_KEY=localsecret AGON_TABLE_NAME=agon \
//!   cargo run -p agon_services_core --example migrate_team_sports -- --dry-run
//!
//! # A real table: uses your normal AWS credentials, and needs --yes
//! AGON_TABLE_NAME=agon-staging cargo run -p agon_services_core --example migrate_team_sports -- --yes
//! ```
//!
//! Flags:
//! - `--dry-run`: report what would be added, write nothing.
//! - `--yes`: required when there's no `AWS_ENDPOINT_URL` (i.e. a real table).
//! - `--page-size N`: matches read per page. Default 100.
//! - `--resume '<cursor>'`: continue from the cursor printed after each page.
//!
//! It lists matches through the entity index (`ENTITY#match`), so a table
//! that predates that index needs the entity-index migration first. Each
//! page reads its matches' metas in one batch, then adds each (team, sport)
//! pair with the same conditional update the worker uses
//! (`Dao::add_team_sport`): it only appends a sport that isn't on the list
//! and never creates a team, so a re-run adds nothing. Sports go on in the
//! order the matches are listed (oldest first), after any the team already
//! has. Throttling is retried with backoff.

use std::collections::BTreeSet;
use std::time::Duration;

use agon_services_core::dao::Dao;
use agon_services_core::dao::entity_index::EntityKind;

struct Args {
    dry_run: bool,
    yes: bool,
    page_size: u32,
    resume: Option<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        dry_run: false,
        yes: false,
        page_size: 100,
        resume: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |n: &str| it.next().ok_or_else(|| format!("{n} needs a value"));
        match arg.as_str() {
            "--dry-run" => a.dry_run = true,
            "--yes" => a.yes = true,
            "--page-size" => {
                a.page_size = value("--page-size")?
                    .parse()
                    .map_err(|_| "bad --page-size")?
            }
            "--resume" => a.resume = Some(value("--resume")?),
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    if a.page_size == 0 {
        return Err("--page-size must be at least 1".into());
    }
    Ok(a)
}

/// Retry transient failures (throttling) with backoff: 0.5s, 1s, 2s, 4s.
async fn retry<T, F, Fut>(mut f: F) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, String>>,
{
    let mut delay = Duration::from_millis(500);
    let mut last = String::new();
    for attempt in 0..5 {
        match f().await {
            Ok(v) => return Ok(v),
            Err(e) => {
                last = e;
                if attempt < 4 {
                    tokio::time::sleep(delay).await;
                    delay *= 2;
                }
            }
        }
    }
    Err(last)
}

#[tokio::main]
async fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let Ok(table) = std::env::var("AGON_TABLE_NAME") else {
        eprintln!("AGON_TABLE_NAME is not set");
        std::process::exit(2);
    };
    let endpoint = std::env::var("AWS_ENDPOINT_URL_DYNAMODB")
        .or_else(|_| std::env::var("AWS_ENDPOINT_URL"))
        .ok();
    println!(
        "table: {table}\nendpoint: {}\nmode: {}",
        endpoint.as_deref().unwrap_or("AWS (no endpoint override)"),
        if args.dry_run {
            "dry run (no writes)"
        } else {
            "write"
        }
    );
    if endpoint.is_none() && !args.dry_run && !args.yes {
        eprintln!("This is a real AWS table. Re-run with --yes to write (or --dry-run first).");
        std::process::exit(2);
    }

    let dao = Dao::from_env(table).await;
    let mut cursor = args.resume.clone();
    // Pairs already handled this run, so a team in many matches of one sport
    // costs one write, not one per match.
    let mut done: BTreeSet<(String, String)> = BTreeSet::new();
    let (mut matches, mut added, mut already, mut failed, mut pages) =
        (0u64, 0u64, 0u64, 0u64, 0u64);
    loop {
        let page = match retry(|| async {
            dao.list_entity_ids(EntityKind::Match, false, cursor.as_deref(), args.page_size)
                .await
                .map_err(|e| e.to_string())
        })
        .await
        {
            Ok(p) => p,
            Err(e) => {
                eprintln!("listing matches failed: {e}");
                if let Some(c) = &cursor {
                    eprintln!("resume with: --resume '{c}'");
                }
                std::process::exit(1);
            }
        };
        let metas = match retry(|| async {
            dao.batch_get_match_metas(&page.items)
                .await
                .map_err(|e| e.to_string())
        })
        .await
        {
            Ok(m) => m,
            Err(e) => {
                eprintln!("reading matches failed: {e}");
                if let Some(c) = &cursor {
                    eprintln!("resume with: --resume '{c}'");
                }
                std::process::exit(1);
            }
        };
        matches += metas.len() as u64;

        // In listing order (oldest first), so a team's sports go on in the
        // order it first played them.
        let mut pairs: Vec<(String, String)> = Vec::new();
        for id in &page.items {
            let Some(m) = metas.get(id) else { continue };
            for side in m.sides.values() {
                if let Some(team_id) = &side.team_id {
                    let pair = (team_id.clone(), m.match_type.clone());
                    if done.insert(pair.clone()) {
                        pairs.push(pair);
                    }
                }
            }
        }

        if args.dry_run {
            let team_ids: Vec<String> = pairs.iter().map(|(t, _)| t.clone()).collect();
            match retry(|| async {
                dao.batch_get_team_metas(&team_ids)
                    .await
                    .map_err(|e| e.to_string())
            })
            .await
            {
                Ok(teams) => {
                    for (team_id, sport) in &pairs {
                        match teams.get(team_id) {
                            Some(t) if !t.sports.contains(sport) => {
                                added += 1;
                                println!("would add {sport} to team {team_id}");
                            }
                            _ => already += 1,
                        }
                    }
                }
                Err(e) => {
                    failed += pairs.len() as u64;
                    eprintln!("reading teams failed: {e}");
                }
            }
        } else {
            for (team_id, sport) in &pairs {
                match retry(|| async {
                    dao.add_team_sport(team_id, sport)
                        .await
                        .map_err(|e| e.to_string())
                })
                .await
                {
                    Ok(true) => added += 1,
                    Ok(false) => already += 1,
                    Err(e) => {
                        failed += 1;
                        eprintln!("failed adding {sport} to team {team_id}: {e}");
                    }
                }
            }
        }

        pages += 1;
        cursor = page.next_cursor;
        match &cursor {
            Some(c) => println!(
                "page {pages}: matches {matches}, {} {added}, already there {already}, failed {failed}; resume: --resume '{c}'",
                if args.dry_run { "would add" } else { "added" }
            ),
            None => break,
        }
    }
    println!(
        "done: matches {matches}, {} {added}, already there {already}, failed {failed}",
        if args.dry_run { "would add" } else { "added" }
    );
    std::process::exit(if failed == 0 { 0 } else { 1 });
}
