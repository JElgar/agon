import { Link } from "react-router-dom";
import { showsPlayerPictures, SidePlayers } from "@/components/agon/SidePlayers";
import type { components } from "@/types/api";
import { Avatar } from "@/components/agon/Avatar";
import { GameScores } from "@/components/agon/GameScores";
import { shortDate } from "@/lib/datetime";
import { sideDisplayName } from "@/lib/members";
import { cn } from "@/lib/utils";
import { gameColumns, matchHeadline } from "@/lib/score";
import { resolveSideColour } from "@/lib/sideColours";

type TournamentMatchSummary = components["schemas"]["TournamentMatchSummary"];
type Score = components["schemas"]["Score"];
type Rules = Pick<components["schemas"]["Match"], "match_type" | "format">;

/** One fixture as a card: its date, a status chip (full time, live, or the
 *  kick-off time while it's still to come), both sides with their score and
 *  the winner in bold. A finished football match also lists who scored. */
export function TournamentMatchRow({
  match,
  rules,
}: {
  match: TournamentMatchSummary;
  /** The sport and format the tournament's matches are played to. */
  rules: Rules;
}) {
  const winnerId = match.confirmed_score?.winner_side_id;
  const score = match.confirmed_score?.score;
  const totals = score ? matchHeadline(rules, score) : {};
  const hasScore = match.status !== "scheduled" && score !== undefined;
  const games = hasScore ? gameColumns(rules, score) : null;
  const scorers = score ? scorersLine(score) : null;
  const chip =
    match.status === "completed"
      ? "FT"
      : match.status === "in_progress"
        ? "Live"
        : match.status === "cancelled"
          ? "Cancelled"
          : kickOffTime(match.starts_at);
  const chipClass =
    match.status === "in_progress"
      ? "bg-red-100 text-red-700"
      : match.status === "scheduled"
        ? "bg-primary/10 text-primary"
        : "bg-border text-ink-mid";

  return (
    <Link
      to={`/matches/${match.id}`}
      className="flex flex-col gap-1 rounded-[20px] border bg-card px-4 py-3"
    >
      <div className="flex items-center justify-between gap-2 pb-1">
        <span className="text-xs font-semibold text-muted-foreground">
          {shortDate(match.starts_at)}
        </span>
        <span
          className={cn(
            "inline-flex h-[22px] items-center rounded-full px-2.5 text-[11px] font-bold",
            chipClass,
          )}
        >
          {chip}
        </span>
      </div>
      {match.sides.slice(0, 2).map((side, index) => {
        const other = match.sides[1 - index];
        const name = sideDisplayName(side) ?? "Side";
        const decided = winnerId !== undefined;
        const won = winnerId === side.id;
        return (
          <div key={side.id} className="@container flex min-h-9 items-center gap-2.5">
            {showsPlayerPictures(side) ? (
              <SidePlayers side={side} size={28} />
            ) : side.team_id ? (
              <Avatar
                name={name}
                imageUrl={side.team_logo?.image_url}
                size="md"
              />
            ) : (
              <span
                className="m-2 size-3 shrink-0 rounded-full"
                style={{ background: resolveSideColour(side) }}
                aria-hidden
              />
            )}
            <span
              className={cn(
                "flex-1 truncate text-[15px]",
                won || !decided ? "font-bold" : "font-semibold text-muted-foreground",
              )}
            >
              {name}
            </span>
            {games ? (
              <GameScores
                mine={games[side.id] ?? []}
                theirs={(other && games[other.id]) || []}
                total={totals[side.id] ?? 0}
                lost={decided && !won}
                live={match.status === "in_progress"}
              />
            ) : hasScore && (
              <span
                className={cn(
                  "min-w-6 text-right font-display text-xl font-extrabold",
                  match.status === "in_progress" && "text-red-700",
                  decided && !won && "text-muted-foreground",
                )}
              >
                {totals[side.id] ?? 0}
              </span>
            )}
          </div>
        );
      })}
      {scorers && (
        <p className="mt-1 border-t pt-2 text-xs text-muted-foreground">
          {scorers}
        </p>
      )}
    </Link>
  );
}

/** "Jamie Turner 2, Ravi Patel": a finished football match's scorers, most
 *  goals first. Null for another sport or a score with no goal detail. */
function scorersLine(score: Score): string | null {
  if (score.type !== "Football" || !score.goals) return null;
  const counts = new Map<string, number>();
  for (const goal of score.goals) {
    if (goal.own_goal || !goal.scorer_player_id) continue;
    const name = score.players?.[goal.scorer_player_id]?.name;
    if (name) counts.set(name, (counts.get(name) ?? 0) + 1);
  }
  if (counts.size === 0) return null;
  return [...counts]
    .sort((a, b) => b[1] - a[1])
    .map(([name, n]) => (n > 1 ? `${name} ${n}` : name))
    .join(", ");
}

/** "7:30 PM": when a fixture that hasn't started kicks off. */
function kickOffTime(iso: string): string {
  return new Date(iso).toLocaleTimeString(undefined, {
    hour: "numeric",
    minute: "2-digit",
  });
}
