import { useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router-dom";
import { Shuffle } from "lucide-react";
import { isLiveScoredSport } from "@/lib/sports";
import { fetchClient } from "@/lib/api-client";
import type { components } from "@/types/api";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { DateTimePicker } from "@/components/ui/date-time-picker";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@/components/ui/sheet";
import { Avatar } from "@/components/agon/Avatar";
import {
  AutoAssignSheet,
  type PoolMember,
} from "@/components/agon/AutoAssignSheet";
import { ColourSwatches } from "@/components/agon/logmatch/parts";
import {
  MAX_START_HOURS_IN_PAST,
  isTooFarInPast,
  toDateTimeLocal,
} from "@/lib/datetime";
import { cn } from "@/lib/utils";
import { SIDE_COLOURS, colourFromName } from "@/lib/sideColours";
import { isSmallSide } from "@/lib/members";
import type { TournamentEntry } from "@/lib/tournaments";
import { useEntrantDisplays } from "@/pages/TournamentEntriesPage";

type Tournament = components["schemas"]["Tournament"];
type TournamentMatchSummary = components["schemas"]["TournamentMatchSummary"];
type TournamentStandingsRow = components["schemas"]["TournamentStandingsRow"];
type CreateMatchInput = components["schemas"]["CreateMatchInput"];

type RoundChoice = "a" | "b" | "out";

// The colours a first round's sides start with: lights and darks.
const LIGHTS_COLOUR = SIDE_COLOURS.find((c) => c.label === "Whites")!.hex;
const DARKS_COLOUR = SIDE_COLOURS.find((c) => c.label === "Blacks")!.hex;

/** A prefilled value with an Edit button that opens its editor in place. */
function SummaryRow({
  label,
  summary,
  editing,
  onEdit,
  children,
}: {
  label: string;
  summary: ReactNode;
  editing: boolean;
  onEdit: () => void;
  children: ReactNode;
}) {
  return (
    <div className="flex flex-col gap-2 rounded-xl border bg-card py-1 pl-3.5 pr-2">
      <div className="flex min-h-11 items-center gap-3">
        <span className="w-14 shrink-0 text-xs font-semibold uppercase tracking-wider text-muted-foreground">
          {label}
        </span>
        <span className="min-w-0 flex-1 truncate">{summary}</span>
        <Button type="button" size="sm" variant="secondary" onClick={onEdit}>
          {editing ? "Done" : "Edit"}
        </Button>
      </div>
      {editing && (
        <div className="flex flex-col gap-2 pb-2 pr-1">{children}</div>
      )}
    </div>
  );
}

/**
 * Adds a round to a rotating tournament, on one page: when it starts and
 * what the sides are called (prefilled, each with an Edit button), then who
 * plays on which side. Each round is a
 * match (`POST /matches` with `tournament_id`) with two ad-hoc sides; the
 * tournament's entries are the pool, each put on a side or left out so
 * people can sit a round out. The sides start from the last round's names,
 * colours and size. When it opens straight after a round was scored,
 * `afterScoring` adds a note and the option to end the tournament instead.
 */
export function AddRoundSheet({
  tournament,
  rounds,
  pool,
  standings,
  open,
  onOpenChange,
  afterScoring,
  onEnd,
}: {
  tournament: Tournament;
  rounds: TournamentMatchSummary[];
  pool: TournamentEntry[];
  /** Each entrant's record so far: rounds played decide who sits out, and
   *  wins per round played balance the sides. */
  standings: TournamentStandingsRow[];
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Set when the sheet opens right after a round was finished. */
  afterScoring?: boolean;
  /** Shown with `afterScoring`: end the tournament instead of adding a round. */
  onEnd?: () => void;
}) {
  const roundCount = rounds.length;
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  // Standings only count scored rounds. A round that's still to be played
  // or scored has already taken its players' turns, so its roster counts
  // towards rounds played too.
  const unscored = rounds.filter(
    (r) => !r.confirmed_score && r.status !== "cancelled",
  );
  const unscoredRostersQuery = useQuery({
    queryKey: [
      "tournament",
      tournament.id,
      "unscored-rosters",
      unscored.map((r) => r.id),
    ],
    enabled: open && unscored.length > 0,
    queryFn: () =>
      Promise.all(
        unscored.map(async (r) => {
          const { data, error } = await fetchClient.GET("/matches/{match_id}", {
            params: { path: { match_id: r.id } },
          });
          if (error || !data)
            throw new Error("Could not load the rounds still to be scored");
          return data.players
            .filter(
              (p) =>
                p.side_id &&
                (!p.member.invitation ||
                  p.member.invitation.status === "accepted"),
            )
            .map((p) =>
              "user_id" in p.member ? p.member.user_id : p.member.id,
            );
        }),
      ),
  });
  const played = new Map(standings.map((r) => [r.entrant_id, r.played]));
  for (const roster of unscoredRostersQuery.data ?? []) {
    for (const id of roster) played.set(id, (played.get(id) ?? 0) + 1);
  }
  const playedReady = unscored.length === 0 || unscoredRostersQuery.isSuccess;
  const [startsAt, setStartsAt] = useState(() => toDateTimeLocal(new Date()));
  // Anyone the organiser hasn't picked a side for alternates between the
  // sides, in pool order.
  const [choices, setChoices] = useState<Record<string, RoundChoice>>({});
  const displays = useEntrantDisplays(
    pool.filter((e) => !e.display_name).map((e) => e.entrant_id),
    tournament.entry_audience,
  );
  const nameOf = (e: TournamentEntry) =>
    e.display_name ?? displays.get(e.entrant_id)?.name ?? e.entrant_id;
  const lastRoundId = [...rounds]
    .filter((r) => r.status !== "cancelled")
    .sort((x, y) => +new Date(y.starts_at) - +new Date(x.starts_at))[0]?.id;
  // The last round's sides and roster size are the starting point for this
  // one: the same side names and colours, the same number a side.
  const lastRoundQuery = useQuery({
    queryKey: ["tournament", tournament.id, "last-round", lastRoundId],
    enabled: open && !!lastRoundId,
    queryFn: async () => {
      const { data, error } = await fetchClient.GET("/matches/{match_id}", {
        params: { path: { match_id: lastRoundId! } },
      });
      if (error || !data) throw new Error("Could not load the last round");
      const counts = new Map<string, number>();
      for (const p of data.players)
        if (p.side_id) counts.set(p.side_id, (counts.get(p.side_id) ?? 0) + 1);
      return {
        perSide: Math.max(0, ...counts.values()),
        sides: data.sides.slice(0, 2).map((side) => ({
          name: side.name ?? "",
          colour: side.colour ?? undefined,
        })),
      };
    },
  });
  const last = lastRoundQuery.data;
  const [sideAEdit, setSideA] = useState<string | null>(null);
  const [sideBEdit, setSideB] = useState<string | null>(null);
  const sideA = sideAEdit ?? (last?.sides[0]?.name || "Lights");
  const sideB = sideBEdit ?? (last?.sides[1]?.name || "Darks");
  const [colourEdit, setColourEdit] = useState<Record<0 | 1, string | null>>({
    0: null,
    1: null,
  });
  // The first round of a tournament starts as lights and darks.
  const fallbackColour = (index: 0 | 1) =>
    index === 0 ? LIGHTS_COLOUR : DARKS_COLOUR;
  const colourOf = (name: string, index: 0 | 1) =>
    colourEdit[index] ??
    // A round between small sides saves no names, only colours.
    (last && !last.sides[index]?.name ? last.sides[index]?.colour : undefined) ??
    colourFromName(name) ??
    (name === last?.sides[index]?.name
      ? last.sides[index].colour
      : undefined) ??
    (last ? SIDE_COLOURS[index].hex : fallbackColour(index));
  // The last round's size wins, else the tournament's own setting; with
  // neither, everyone plays.
  const defaultPerSide = last?.perSide || tournament.squad_size || undefined;
  const [everyoneEdit, setEveryoneEdit] = useState<boolean | null>(null);
  const everyone = everyoneEdit ?? !defaultPerSide;
  const [perSideEdit, setPerSide] = useState<number | null>(null);
  const sizeValue =
    perSideEdit ?? defaultPerSide ?? Math.max(1, Math.floor(pool.length / 2));
  const perSide = everyone ? "" : String(sizeValue);
  const sittingOut = (): Set<string> => {
    const cap = Number(perSide);
    const seats = cap > 0 ? cap * 2 : pool.length;
    return new Set(
      pool.length > seats
        ? pool
            .map((e, i) => ({ e, i }))
            .sort(
              (x, y) =>
                (played.get(y.e.entrant_id) ?? 0) -
                  (played.get(x.e.entrant_id) ?? 0) || y.i - x.i,
            )
            .slice(0, pool.length - seats)
            .map(({ e }) => e.entrant_id)
        : [],
    );
  };
  // Until the organiser picks, whoever is due a rest sits out and the rest
  // alternate between the sides, so a round is one click away.
  const defaultSitting = playedReady ? sittingOut() : new Set<string>();
  const defaultChoices = new Map<string, RoundChoice>();
  pool
    .filter((e) => !defaultSitting.has(e.entrant_id))
    .forEach((e, n) =>
      defaultChoices.set(e.entrant_id, n % 2 === 0 ? "a" : "b"),
    );
  const choiceOf = (e: TournamentEntry): RoundChoice =>
    choices[e.entrant_id] ?? defaultChoices.get(e.entrant_id) ?? "out";
  const [autoOpen, setAutoOpen] = useState(false);
  const [autoMembers, setAutoMembers] = useState<PoolMember[]>([]);

  // With a cap per side and more people than fit, those who have played
  // the most rounds sit out, so games played never differ by more than one
  // between people who've been in since the start. Someone who joins late
  // starts on 0 and plays every round until they've caught up. Ties sit out
  // the latest to join first.
  // Whoever's left is split into balanced sides in the sheet.
  const startAutoPick = () => {
    const sitting = sittingOut();
    setChoices((prev) => {
      const next = { ...prev };
      for (const e of pool)
        if (sitting.has(e.entrant_id)) next[e.entrant_id] = "out";
      return next;
    });
    setAutoMembers(
      pool
        .filter((e) => !sitting.has(e.entrant_id))
        .map((e) => ({
          id: e.entrant_id,
          userId: e.display_name ? undefined : e.entrant_id,
          name: nameOf(e),
          imageUrl: displays.get(e.entrant_id)?.imageUrl,
          currentSide: null,
        })),
    );
    setAutoOpen(true);
  };
  // Which of the prefilled rows (the start time, or both sides' names and colours) is open for editing.
  const [editing, setEditing] = useState<"time" | "sides" | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const wins = new Map(standings.map((r) => [r.entrant_id, r.won]));
  // One or two a side are shown by their players' names, so need none of
  // their own.
  const onSide = (c: "a" | "b") => pool.filter((e) => choiceOf(e) === c);
  const largestSide = Math.max(onSide("a").length, onSide("b").length);
  const byPlayers = largestSide > 0 && isSmallSide(largestSide);
  const sideTitle = (c: "a" | "b") => {
    const fallback = c === "a" ? "Side A" : "Side B";
    return byPlayers ? fallback : (c === "a" ? sideA : sideB) || fallback;
  };
  const timeError =
    startsAt && isTooFarInPast(startsAt)
      ? `A match can't start more than ${MAX_START_HOURS_IN_PAST} hours in the past`
      : null;
  const canSave =
    !!startsAt &&
    !timeError &&
    (byPlayers ||
      (sideA.trim() !== "" && sideB.trim() !== "" && sideA !== sideB));

  const mutation = useMutation({
    mutationFn: async () => {
      const body: CreateMatchInput = {
        tournament_id: tournament.id,
        match_type: tournament.match_type,
        name: tournament.name,
        description: "",
        starts_at: new Date(startsAt).toISOString(),
        format: tournament.match_format,
        sides: [
          {
            client_id: "a",
            name: byPlayers ? undefined : sideA.trim(),
            colour: byPlayers ? undefined : colourOf(sideA, 0),
            max_players: byPlayers ? largestSide : undefined,
          },
          {
            client_id: "b",
            name: byPlayers ? undefined : sideB.trim(),
            colour: byPlayers ? undefined : colourOf(sideB, 1),
            max_players: byPlayers ? largestSide : undefined,
          },
        ],
        invites: [],
      };
      const { data: created, error } = await fetchClient.POST("/matches", {
        body,
      });
      if (error || !created)
        throw new Error(
          typeof error === "string" ? error : "Could not add this round",
        );

      const sideIds = { a: created.sides[0]?.id, b: created.sides[1]?.id };
      const onRoster = new Map(
        created.players.flatMap((p) =>
          p.member.type === "User"
            ? [[p.member.user_id, p.member.id] as const]
            : [],
        ),
      );
      const added: components["schemas"]["AddMatchPlayerInput"][] = [];
      const moved: components["schemas"]["SetPlayerSideInput"][] = [];
      pool.forEach((e) => {
        const choice = choiceOf(e);
        if (choice === "out") return;
        const side_id = sideIds[choice];
        const existing = onRoster.get(e.entrant_id);
        if (e.display_name)
          added.push({
            display_name: e.display_name,
            player_id: e.entrant_id,
            side_id,
          });
        else if (existing) moved.push({ player_id: existing, side_id });
        else added.push({ user_id: e.entrant_id, side_id });
      });
      if (added.length > 0 || moved.length > 0) {
        const { error: rosterError } = await fetchClient.PATCH(
          "/matches/{match_id}",
          {
            params: { path: { match_id: created.id } },
            body: { added_players: added, side_assignments: moved },
          },
        );
        if (rosterError)
          throw new Error(
            "The round was created, but its players could not be added",
          );
      }
      return created;
    },
    onSuccess: (created) => {
      queryClient.invalidateQueries({
        queryKey: ["tournament", tournament.id, "matches"],
      });
      // A round that starts now goes straight to scoring.
      const live =
        isLiveScoredSport(created.match_type) &&
        new Date(startsAt) <= new Date();
      onOpenChange(false);
      navigate(live ? `/matches/${created.id}/live` : `/matches/${created.id}`);
    },
  });

  const dealRandomly = () => {
    const sitting = sittingOut();
    const players = pool
      .filter((e) => !sitting.has(e.entrant_id))
      .map((e) => ({ id: e.entrant_id, key: Math.random() }))
      .sort((x, y) => x.key - y.key);
    const next: Record<string, RoundChoice> = {};
    for (const e of pool)
      if (sitting.has(e.entrant_id)) next[e.entrant_id] = "out";
    players.forEach((p, n) => (next[p.id] = n % 2 === 0 ? "a" : "b"));
    setChoices(next);
    setSelected(null);
  };
  const choose = (id: string, c: RoundChoice) => {
    setChoices((prev) => ({ ...prev, [id]: c }));
    setSelected(null);
  };
  const sideColour = (c: "a" | "b") =>
    c === "a" ? colourOf(sideA, 0) : colourOf(sideB, 1);
  const selectedEntry = pool.find((e) => e.entrant_id === selected);
  const selectedChoice = selectedEntry ? choiceOf(selectedEntry) : null;
  const Chip = ({ e }: { e: TournamentEntry }) => (
    <button
      type="button"
      aria-pressed={selected === e.entrant_id}
      onClick={() =>
        setSelected((prev) => (prev === e.entrant_id ? null : e.entrant_id))
      }
      className={cn(
        "flex min-h-12 items-center gap-2 rounded-[10px] border bg-card px-2 py-1.5 text-left",
        selected === e.entrant_id && "border-2 border-primary bg-primary/5",
      )}
    >
      <Avatar
        name={nameOf(e)}
        imageUrl={displays.get(e.entrant_id)?.imageUrl}
        size="md"
      />
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="line-clamp-2 break-words text-sm font-semibold leading-tight">
          {nameOf(e)}
        </span>
        {playedReady && (
          <span className="text-xs text-muted-foreground">
            {wins.get(e.entrant_id) ?? 0}W · {played.get(e.entrant_id) ?? 0}P
          </span>
        )}
      </span>
    </button>
  );
  const column = (c: "a" | "b") => {
    const members = pool.filter((e) => choiceOf(e) === c);
    return (
      <div className="flex min-w-0 flex-1 flex-col gap-1.5 rounded-[14px] bg-muted p-2.5">
        <span className="flex items-center gap-1.5 text-sm font-bold">
          {!byPlayers && (
            <span
              className="size-3 rounded-full"
              style={{ background: sideColour(c) }}
            />
          )}
          <span className="min-w-0 flex-1 truncate">
            {sideTitle(c)}
          </span>
          <span className="text-xs font-medium text-muted-foreground">
            {members.length}
          </span>
        </span>
        {members.map((e) => (
          <Chip key={e.entrant_id} e={e} />
        ))}
      </div>
    );
  };
  const sitting = pool.filter((e) => choiceOf(e) === "out");
  const stepper = (delta: number) => setPerSide(Math.max(1, sizeValue + delta));

  return (
    <>
      <Sheet open={open} onOpenChange={onOpenChange}>
        <SheetContent
          side="bottom"
          className="mx-auto flex max-h-[92vh] w-full max-w-xl flex-col gap-4 overflow-y-auto rounded-t-[20px] bg-background p-4"
        >
          <SheetHeader className="space-y-1 p-0 pr-8 text-left">
            <SheetTitle className="font-display text-xl font-extrabold">
              {`Round ${roundCount + 1}`}
            </SheetTitle>
            <SheetDescription>
              {pool.length} in the pool · {tournament.name}
            </SheetDescription>
          </SheetHeader>

          {afterScoring && (
            <p className="rounded-[14px] border bg-primary/5 p-3 text-sm">
              The last round is saved. Set up the next one while everyone is
              still here.
            </p>
          )}

          <div className="flex flex-col gap-2">
            <SummaryRow
              label="Starts"
              editing={editing === "time"}
              onEdit={() => setEditing(editing === "time" ? null : "time")}
              summary={
                <span className="text-[15px] font-bold">
                  {new Date(startsAt) <= new Date(Date.now() + 60_000)
                    ? "Now · "
                    : ""}
                  {new Date(startsAt).toLocaleTimeString([], {
                    hour: "numeric",
                    minute: "2-digit",
                  })}
                </span>
              }
            >
              <DateTimePicker value={startsAt} onChange={setStartsAt} />
            </SummaryRow>
            {timeError && (
              <p className="text-xs text-destructive">{timeError}</p>
            )}
            {!byPlayers && (
              <SummaryRow
                label="Sides"
                editing={editing === "sides"}
                onEdit={() => setEditing(editing === "sides" ? null : "sides")}
                summary={
                  <span className="flex min-w-0 items-center gap-2 text-[15px] font-bold">
                    <span
                      className="size-3 shrink-0 rounded-full border border-black/10"
                      style={{ background: colourOf(sideA, 0) }}
                    />
                    <span className="truncate">{sideA || "Side A"}</span>
                    <span className="text-xs font-medium text-muted-foreground">
                      vs
                    </span>
                    <span
                      className="size-3 shrink-0 rounded-full border border-black/10"
                      style={{ background: colourOf(sideB, 1) }}
                    />
                    <span className="truncate">{sideB || "Side B"}</span>
                  </span>
                }
              >
                {([0, 1] as const).map((index) => {
                  const name = index === 0 ? sideA : sideB;
                  const label = index === 0 ? "Side A" : "Side B";
                  return (
                    <div key={index} className="flex flex-col gap-2">
                      <Input
                        aria-label={`${label} name`}
                        value={name}
                        onChange={(e) =>
                          (index === 0 ? setSideA : setSideB)(e.target.value)
                        }
                      />
                      <ColourSwatches
                        label={`${label} colour`}
                        value={colourOf(name, index)}
                        onChange={(hex) =>
                          setColourEdit((prev) => ({ ...prev, [index]: hex }))
                        }
                      />
                    </div>
                  );
                })}
              </SummaryRow>
            )}
          </div>

          <>
            <div className="flex flex-col gap-2">
              <Label>Players per side</Label>
              <div
                role="group"
                aria-label="Players per side"
                className="grid grid-cols-2 gap-1 rounded-xl bg-muted p-1"
              >
                {([true, false] as const).map((value) => (
                  <button
                    key={String(value)}
                    type="button"
                    aria-pressed={everyone === value}
                    onClick={() => setEveryoneEdit(value)}
                    className={cn(
                      "h-10 rounded-[9px] text-sm font-semibold text-muted-foreground",
                      everyone === value &&
                        "bg-card font-bold text-foreground shadow-sm",
                    )}
                  >
                    {value ? "Everyone plays" : "Set a size"}
                  </button>
                ))}
              </div>
              {!everyone && (
                <div className="flex items-center gap-3">
                  <Button
                    type="button"
                    variant="outline"
                    size="icon"
                    className="size-11"
                    aria-label="Fewer players per side"
                    onClick={() => stepper(-1)}
                  >
                    −
                  </Button>
                  <span className="min-w-7 text-center font-display text-2xl font-extrabold">
                    {sizeValue}
                  </span>
                  <Button
                    type="button"
                    variant="outline"
                    size="icon"
                    className="size-11"
                    aria-label="More players per side"
                    onClick={() => stepper(1)}
                  >
                    +
                  </Button>
                  <span className="flex-1 text-xs text-muted-foreground">
                    Extra players sit out, those who have played most first.
                  </span>
                </div>
              )}
            </div>
            <div className="flex gap-2">
              <Button
                type="button"
                variant="outline"
                className="h-11 flex-1"
                disabled={pool.length < 2 || !playedReady}
                onClick={dealRandomly}
              >
                <Shuffle className="size-4" /> Shuffle
              </Button>
              <Button
                type="button"
                variant="outline"
                className="h-11 flex-1 border-2 border-primary bg-primary/5 font-bold"
                disabled={pool.length < 2 || !playedReady}
                onClick={startAutoPick}
              >
                Auto balanced
              </Button>
            </div>
            {unscoredRostersQuery.isError && (
              <p className="text-xs text-destructive">
                {unscoredRostersQuery.error.message}
              </p>
            )}
            <div className="flex gap-2">
              {column("a")}
              {column("b")}
            </div>
            {selectedEntry && selectedChoice && (
              <div className="flex items-center gap-2 rounded-[14px] bg-foreground p-2 text-background">
                <span className="min-w-0 truncate px-1.5 text-sm font-bold">
                  {nameOf(selectedEntry)}
                </span>
                {(["a", "b"] as const)
                  .filter((c) => c !== selectedChoice)
                  .map((c) => (
                    <Button
                      key={c}
                      type="button"
                      variant="secondary"
                      className="h-10 flex-1"
                      onClick={() => choose(selectedEntry.entrant_id, c)}
                    >
                      Move to{" "}
                      {sideTitle(c)}
                    </Button>
                  ))}
                {selectedChoice !== "out" && (
                  <Button
                    type="button"
                    variant="secondary"
                    className="h-10 flex-1 bg-background/20 text-background hover:bg-background/30"
                    onClick={() => choose(selectedEntry.entrant_id, "out")}
                  >
                    Sit out
                  </Button>
                )}
              </div>
            )}
            <div className="flex flex-col gap-2">
              <Label>Sitting out · {sitting.length}</Label>
              {sitting.length > 0 ? (
                <div className="grid grid-cols-2 gap-1.5">
                  {sitting.map((e) => (
                    <Chip key={e.entrant_id} e={e} />
                  ))}
                </div>
              ) : (
                <p className="rounded-[14px] border-2 border-dashed p-3 text-center text-sm text-muted-foreground">
                  Tap a player and choose Sit out. With a smaller side size,
                  whoever has played the most sits out first.
                </p>
              )}
            </div>
            <p className="text-center text-xs text-muted-foreground">
              W = wins, P = rounds played in this tournament. Tap a player to
              move them.
            </p>
            {mutation.isError && (
              <p className="text-sm text-destructive">
                {mutation.error.message}
              </p>
            )}
            <div className="flex gap-2">
              <Button
                type="button"
                variant="outline"
                className="h-12"
                onClick={() => onOpenChange(false)}
              >
                Cancel
              </Button>
              <Button
                type="button"
                className="h-12 flex-1"
                disabled={!canSave || mutation.isPending}
                onClick={() => mutation.mutate()}
              >
                {mutation.isPending
                  ? "Adding…"
                  : `Start round ${roundCount + 1}`}
              </Button>
            </div>
            {afterScoring && onEnd && (
              <Button
                type="button"
                variant="ghost"
                className="text-destructive hover:text-destructive"
                onClick={onEnd}
              >
                End tournament instead
              </Button>
            )}
          </>
        </SheetContent>
      </Sheet>
      <AutoAssignSheet
        open={autoOpen}
        onOpenChange={setAutoOpen}
        target={{
          kind: "round",
          sport: tournament.match_type,
          subtitle: `Round ${roundCount + 1}`,
          members: autoMembers,
          tournamentRecords: new Map(
            standings.map((r) => [
              r.entrant_id,
              {
                played: r.played,
                wins: r.won,
                draws: r.drawn,
                losses: r.lost,
              },
            ]),
          ),
          sides: [
            {
              id: "a",
              name: sideTitle("a"),
              colour: colourOf(sideA, 0),
            },
            {
              id: "b",
              name: sideTitle("b"),
              colour: colourOf(sideB, 1),
            },
          ],
          onChoose: (sideByMember) =>
            setChoices((prev) => {
              const next = { ...prev };
              for (const [id, index] of sideByMember)
                next[id] = index === 0 ? "a" : "b";
              return next;
            }),
          onApplied: () => {},
        }}
      />
    </>
  );
}
