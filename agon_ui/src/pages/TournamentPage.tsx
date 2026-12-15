import { useState } from "react";
import { useQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useParams } from "react-router-dom";
import { ChevronLeft, Plus, Shuffle, Users } from "lucide-react";
import { fetchClient } from "@/lib/api-client";
import type { components } from "@/types/api";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { DateTimePicker } from "@/components/ui/date-time-picker";
import { Avatar } from "@/components/agon/Avatar";
import {
  AutoAssignSheet,
  type PoolMember,
} from "@/components/agon/AutoAssignSheet";
import { CARD, FormSection } from "@/components/agon/logmatch/parts";
import {
  MAX_START_HOURS_IN_PAST,
  isTooFarInPast,
  toDateTimeLocal,
} from "@/lib/datetime";
import { sideDisplayName } from "@/lib/members";
import { SIDE_COLOURS, colourFromName } from "@/lib/sideColours";
import { sportLabel } from "@/lib/sports";
import {
  groupMatchesByRound,
  listAllTournamentEntries,
  listAllTournamentMatches,
  tournamentEntryAudienceLabel,
  tournamentFormatLabel,
  tournamentStatusLabel,
  type TournamentEntry,
} from "@/lib/tournaments";
import { useEntrantDisplays } from "@/pages/TournamentEntriesPage";
import { TournamentJoinBar } from "@/components/agon/TournamentJoinBar";
import { TournamentWhoCanJoin } from "@/components/agon/TournamentJoinSettings";

type Tournament = components["schemas"]["Tournament"];
type TournamentMatchSummary = components["schemas"]["TournamentMatchSummary"];
type TournamentStandingsRow = components["schemas"]["TournamentStandingsRow"];
type CreateMatchInput = components["schemas"]["CreateMatchInput"];
// openapi-typescript emits `Tournament['generation']` as
// `Omit<TournamentGenerationInput, "type"> & unknown` (a codegen quirk on
// this optional discriminated-union field — see `CreateMatchSeriesInput['ends']`
// for the same shape), which drops `type` from the visible fields. Read
// through the actual union type instead of that mangled one.
type TournamentGenerationInput =
  components["schemas"]["TournamentGenerationInput"];

/**
 * Tournament hub: a scheduled tournament shows entries progress and a Start
 * button; a started one shows either a knockout bracket (grouped by round,
 * via `GET /tournaments/{id}/matches`) or a league's standings table (`GET
 * /tournaments/{id}/standings`) plus fixtures by round. Each match row links
 * to the existing `/matches/:id` page for full detail/live scoring.
 */
export function TournamentPage() {
  const { tournamentId } = useParams<{ tournamentId: string }>();
  const navigate = useNavigate();
  const queryClient = useQueryClient();

  const tournamentQuery = useQuery({
    queryKey: ["tournament", tournamentId],
    enabled: !!tournamentId,
    queryFn: async (): Promise<Tournament> => {
      const { data, error } = await fetchClient.GET(
        "/tournaments/{tournament_id}",
        {
          params: { path: { tournament_id: tournamentId! } },
        },
      );
      if (error || !data) throw new Error("Failed to load this tournament");
      return data;
    },
  });

  const tournament = tournamentQuery.data;
  const started =
    tournament?.status === "in_progress" || tournament?.status === "completed";

  // Always fetched, not just pre-start: a manual-generation league's "Add
  // match" picker (below) needs the accepted entrants/squads to choose
  // sides from even once the tournament is under way.
  const entriesQuery = useQuery({
    queryKey: ["tournament", tournamentId, "entries"],
    enabled: !!tournamentId,
    queryFn: () => listAllTournamentEntries(tournamentId!),
  });

  const matchesQuery = useQuery({
    queryKey: ["tournament", tournamentId, "matches"],
    enabled: !!tournamentId && started,
    queryFn: () => listAllTournamentMatches(tournamentId!),
  });

  const standingsQuery = useQuery({
    queryKey: ["tournament", tournamentId, "standings"],
    enabled: !!tournamentId && started && tournament?.format !== "knockout",
    queryFn: async (): Promise<TournamentStandingsRow[]> => {
      const { data, error } = await fetchClient.GET(
        "/tournaments/{tournament_id}/standings",
        {
          params: { path: { tournament_id: tournamentId! } },
        },
      );
      if (error || !data) throw new Error("Failed to load standings");
      return data.rows;
    },
  });

  const maxMutation = useMutation({
    mutationFn: async (max_entries: number | null) => {
      const { error } = await fetchClient.PUT(
        "/tournaments/{tournament_id}/max-entries",
        {
          params: { path: { tournament_id: tournamentId! } },
          body: { max_entries: max_entries ?? undefined },
        },
      );
      if (error)
        throw new Error(
          typeof error === "string" && error ? error : "Could not change the maximum",
        );
    },
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ["tournament", tournamentId] });
    },
  });

  const startMutation = useMutation({
    mutationFn: async () => {
      const { data, error } = await fetchClient.POST(
        "/tournaments/{tournament_id}/start",
        {
          params: { path: { tournament_id: tournamentId! } },
        },
      );
      if (error || !data)
        throw new Error(
          typeof error === "string" ? error : "Could not start this tournament",
        );
      return data;
    },
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ["tournament", tournamentId] });
    },
    onError: (err) => {
      // A teamless tournament's own start failures are always about its
      // entrants (squad assignment, or too few squads) — rather than just
      // blocking on the error, send the organiser straight to the entries
      // page (now a drag-and-drop squad board) with the reason, so they can
      // fix it on the spot instead of bouncing back and forth.
      if (tournament?.entry_audience === "players") {
        navigate(`/tournaments/${tournamentId}/entries`, {
          state: { startBlockedReason: err.message },
        });
      }
    },
  });

  if (!tournament) {
    return (
      <div className="mx-auto w-full max-w-xl md:max-w-2xl">
        <div
          className="h-28 animate-pulse rounded-2xl border bg-card"
          aria-hidden
        />
      </div>
    );
  }

  const entries = entriesQuery.data ?? [];
  const matches = matchesQuery.data ?? [];
  const isRotating = tournament.format === "rotating";
  const entryCount = tournament.entry_count;
  const canStart = !started && entryCount >= tournament.min_teams;
  const isAdmin = tournament.viewer_role != null;
  const requestCount = entries.filter((e) => e.status === "requested").length;

  return (
    <div className="mx-auto -mb-28 flex min-h-[calc(100dvh_-_6rem)] w-full max-w-xl flex-col gap-5 md:mb-0 md:min-h-0 md:max-w-2xl">
      <div className="flex items-center gap-1">
        <Button
          variant="ghost"
          size="icon"
          className="-ml-2"
          onClick={() => navigate(-1)}
          aria-label="Back"
        >
          <ChevronLeft className="size-5" />
        </Button>
        <div className="flex-1">
          <h1 className="font-display text-xl font-extrabold md:text-2xl">
            {tournament.name}
          </h1>
          <p className="text-sm text-muted-foreground">
            {sportLabel(tournament.match_type)} ·{" "}
            {tournamentFormatLabel(tournament.format)} ·{" "}
            {tournamentStatusLabel(tournament.status)}
          </p>
        </div>
      </div>

      {!started && (
        <FormSection
          title="Entries"
          aside={
            <Link
              to={`/tournaments/${tournament.id}/entries`}
              className="underline"
            >
              Manage
            </Link>
          }
        >
          <div className={CARD}>
            <div className="flex items-center gap-2">
              <Users className="size-4 text-muted-foreground" />
              <span className="text-sm font-semibold">
                {entryCount}{" "}
                {tournamentEntryAudienceLabel(
                  tournament.entry_audience,
                ).toLowerCase()}
                {tournament.max_teams ? ` / ${tournament.max_teams}` : ""}
              </span>
            </div>
            <p className="text-xs text-muted-foreground">
              Needs at least {tournament.min_teams} to start.
            </p>
            {isAdmin && ["open", "in_progress"].includes(tournament.status) && (
              <MaxEntriesEditor
                key={tournament.max_teams ?? "none"}
                current={tournament.max_teams ?? null}
                pending={maxMutation.isPending}
                error={maxMutation.isError ? maxMutation.error.message : null}
                onSave={(max) => maxMutation.mutate(max)}
              />
            )}
            {isAdmin && requestCount > 0 && (
              <Link
                to={`/tournaments/${tournament.id}/entries`}
                className="mt-1 block text-xs font-semibold text-primary underline"
              >
                {requestCount} {requestCount === 1 ? 'request' : 'requests'} to join
              </Link>
            )}
          </div>
          {tournament.entry_audience === 'players' && <TournamentWhoCanJoin tournament={tournament} />}
          {startMutation.isError && (
            <p className="text-sm text-destructive">
              {startMutation.error.message}
            </p>
          )}
          {isAdmin && (
            <Button
              size="lg"
              disabled={!canStart || startMutation.isPending}
              onClick={() => startMutation.mutate()}
            >
              {startMutation.isPending ? "Starting…" : "Start tournament"}
            </Button>
          )}
        </FormSection>
      )}

      {isRotating && (
        <PoolSection
          tournament={tournament}
          pool={entries.filter((e) => e.status === "accepted")}
        />
      )}

      {started && tournament.format === "league" && (
        <FormSection title="Standings">
          <StandingsTable
            rows={standingsQuery.data ?? []}
            names={entrantNames(matches)}
          />
        </FormSection>
      )}

      {started && isRotating && (
        <FormSection title="Wins by player">
          <PlayerStandings rows={standingsQuery.data ?? []} />
        </FormSection>
      )}

      {started && (
        <FormSection
          title={
            tournament.format === "knockout"
              ? "Bracket"
              : isRotating
                ? "Rounds"
                : "Fixtures"
          }
        >
          <div className="flex flex-col gap-4">
            {groupMatchesByRound(matches).map(([round, roundMatches]) => (
              <div key={round} className="flex flex-col gap-2">
                <h3 className="px-1 text-xs font-bold uppercase text-muted-foreground">
                  {tournament.format === "knockout"
                    ? roundLabel(round, matches.length)
                    : isRotating
                      ? `Round ${round + 1}`
                      : `Matchday ${round + 1}`}
                </h3>
                <div className={CARD}>
                  {roundMatches.map((match) => (
                    <TournamentMatchRow key={match.id} match={match} />
                  ))}
                </div>
              </div>
            ))}
            {matches.length === 0 && (
              <p className="py-2 text-center text-sm text-muted-foreground">
                No matches yet.
              </p>
            )}
          </div>
        </FormSection>
      )}

      {started && isRotating && tournament.status === "in_progress" && (
        <AddRoundSection
          tournament={tournament}
          rounds={matches}
          pool={entries.filter((e) => e.status === "accepted")}
          standings={standingsQuery.data ?? []}
        />
      )}

      {started &&
        tournament.format === "league" &&
        (tournament.generation as TournamentGenerationInput | undefined)
          ?.type === "Manual" && (
          <AddTournamentMatchSection
            tournament={tournament}
            entries={entriesQuery.data ?? []}
          />
        )}

      <TournamentJoinBar tournament={tournament} />
    </div>
  );
}

/** Who has joined a rotating tournament: the pool every round draws from. */
function PoolSection({
  tournament,
  pool,
}: {
  tournament: Tournament;
  pool: TournamentEntry[];
}) {
  const displays = useEntrantDisplays(
    pool.filter((e) => !e.display_name).map((e) => e.entrant_id),
    tournament.entry_audience,
  );
  return (
    <FormSection
      title={`Joined (${pool.length}${tournament.max_teams ? ` / ${tournament.max_teams}` : ""})`}
      aside={
        <Link
          to={`/tournaments/${tournament.id}/entries`}
          className="underline"
        >
          Manage
        </Link>
      }
    >
      <div className={CARD}>
        {pool.length === 0 && (
          <p className="py-2 text-center text-sm text-muted-foreground">
            No one has joined yet.
          </p>
        )}
        {pool.map((e) => {
          const display = displays.get(e.entrant_id);
          const name = e.display_name ?? display?.name ?? e.entrant_id;
          return (
            <div
              key={e.entrant_id}
              className="flex items-center gap-2.5 border-b py-2 last:border-b-0"
            >
              <Avatar name={name} imageUrl={display?.imageUrl} size="md" />
              <span className="flex-1 truncate text-sm font-semibold">
                {name}
              </span>
              {e.display_name && (
                <span className="text-xs text-muted-foreground">Guest</span>
              )}
            </div>
          );
        })}
      </div>
    </FormSection>
  );
}

type RoundChoice = "a" | "b" | "out";

/**
 * A rotating tournament has no fixtures, so each round is added as a match
 * (`POST /matches` with `tournament_id`): two ad-hoc sides, named and
 * coloured fresh each time. The tournament's entries are the pool: each is
 * put on a side or left out of the round (people can sit a round out), and
 * the round opens with that roster. Converting a live match from its roster
 * editor adds a round too, with the players already placed.
 */
function AddRoundSection({
  tournament,
  rounds,
  pool,
  standings,
}: {
  tournament: Tournament;
  rounds: TournamentMatchSummary[];
  pool: TournamentEntry[];
  /** Each entrant's record so far: rounds played decide who sits out, and
   *  wins per round played balance the sides. */
  standings: TournamentStandingsRow[];
}) {
  const roundCount = rounds.length;
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const [open, setOpen] = useState(true);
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
    enabled: !!lastRoundId,
    queryFn: async () => {
      const { data, error } = await fetchClient.GET("/matches/{match_id}", {
        params: { path: { match_id: lastRoundId! } },
      });
      if (error || !data) throw new Error("Could not load the last round");
      const counts = new Map<string, number>();
      for (const p of data.players)
        if (p.side_id)
          counts.set(p.side_id, (counts.get(p.side_id) ?? 0) + 1);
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
  const sideA = sideAEdit ?? (last?.sides[0]?.name || "Blues");
  const sideB = sideBEdit ?? (last?.sides[1]?.name || "Reds");
  const colourOf = (name: string, index: 0 | 1) =>
    colourFromName(name) ??
    (name === last?.sides[index]?.name ? last.sides[index].colour : undefined) ??
    SIDE_COLOURS[index].hex;
  // The last round's size wins, else the tournament's own setting.
  const defaultPerSide = last?.perSide || tournament.squad_size || undefined;
  const [perSideEdit, setPerSide] = useState<string | null>(null);
  const perSide = perSideEdit ?? (defaultPerSide ? String(defaultPerSide) : "");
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
    .forEach((e, n) => defaultChoices.set(e.entrant_id, n % 2 === 0 ? "a" : "b"));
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
  const timeError =
    startsAt && isTooFarInPast(startsAt)
      ? `A match can't start more than ${MAX_START_HOURS_IN_PAST} hours in the past`
      : null;
  const canSave =
    !!startsAt &&
    !timeError &&
    sideA.trim() !== "" &&
    sideB.trim() !== "" &&
    sideA !== sideB;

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
            name: sideA.trim(),
            colour: colourOf(sideA, 0),
          },
          {
            client_id: "b",
            name: sideB.trim(),
            colour: colourOf(sideB, 1),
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
      navigate(`/matches/${created.id}`);
    },
  });

  return (
    <FormSection
      title="Add round"
      aside={
        !open ? (
          <button
            className="flex items-center gap-1 underline"
            onClick={() => setOpen(true)}
          >
            <Plus className="size-3.5" /> Add
          </button>
        ) : undefined
      }
    >
      {open && (
        <div className={CARD}>
          <p className="text-xs text-muted-foreground">
            Round {roundCount + 1}. Pick a side for each player, or leave them
            out of this round.
          </p>
          <div className="flex flex-col gap-1.5">
            <Label>Starts</Label>
            <DateTimePicker value={startsAt} onChange={setStartsAt} />
            {timeError && (
              <p className="text-xs text-destructive">{timeError}</p>
            )}
          </div>
          <div className="grid grid-cols-2 gap-3">
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="round-side-a">Side A</Label>
              <Input
                id="round-side-a"
                value={sideA}
                onChange={(e) => setSideA(e.target.value)}
              />
            </div>
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="round-side-b">Side B</Label>
              <Input
                id="round-side-b"
                value={sideB}
                onChange={(e) => setSideB(e.target.value)}
              />
            </div>
          </div>
          <div className="flex items-end gap-2">
            <div className="flex flex-1 flex-col gap-1.5">
              <Label htmlFor="round-per-side">
                Players per side (optional)
              </Label>
              <Input
                id="round-per-side"
                type="number"
                min={1}
                placeholder="Everyone plays"
                value={perSide}
                onChange={(e) => setPerSide(e.target.value)}
              />
            </div>
            <Button
              type="button"
              variant="outline"
              disabled={pool.length < 2 || !playedReady}
              onClick={startAutoPick}
            >
              <Shuffle className="size-4" /> Auto-pick sides
            </Button>
          </div>
          {unscoredRostersQuery.isError && (
            <p className="text-xs text-destructive">{unscoredRostersQuery.error.message}</p>
          )}
          <div className="flex flex-col">
            {pool.map((e) => (
              <div
                key={e.entrant_id}
                className="flex items-center gap-2 border-b py-2 last:border-b-0"
              >
                <span className="flex min-w-0 flex-1 flex-col">
                  <span className="truncate text-sm font-semibold">
                    {nameOf(e)}
                  </span>
                  {playedReady && (
                    <span className="text-xs text-muted-foreground">
                      {played.get(e.entrant_id) ?? 0} played
                    </span>
                  )}
                </span>
                {(["a", "b", "out"] as const).map((c) => (
                  <Button
                    key={c}
                    type="button"
                    size="sm"
                    variant={choiceOf(e) === c ? "default" : "outline"}
                    onClick={() =>
                      setChoices((prev) => ({ ...prev, [e.entrant_id]: c }))
                    }
                  >
                    {c === "a"
                      ? sideA || "A"
                      : c === "b"
                        ? sideB || "B"
                        : "Out"}
                  </Button>
                ))}
              </div>
            ))}
          </div>
          {mutation.isError && (
            <p className="text-sm text-destructive">{mutation.error.message}</p>
          )}
          <Button
            disabled={!canSave || mutation.isPending}
            onClick={() => mutation.mutate()}
          >
            {mutation.isPending ? "Adding…" : "Add round"}
          </Button>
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
                  name: sideA || "Side A",
                  colour: colourOf(sideA, 0),
                },
                {
                  id: "b",
                  name: sideB || "Side B",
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
        </div>
      )}
    </FormSection>
  );
}

/**
 * A manual-generation league tournament creates no fixtures on its own (see
 * `TournamentGenerationInput`'s doc comment) — this is how the organiser
 * adds them, one at a time, via `POST /matches` with `tournament_id` set
 * (`CreateMatchInput.tournament_id`). Picks two accepted entrants (teams) or
 * two squads (a teamless tournament), same shape `start_tournament`'s own
 * generation uses.
 */
function AddTournamentMatchSection({
  tournament,
  entries,
}: {
  tournament: Tournament;
  entries: TournamentEntry[];
}) {
  const queryClient = useQueryClient();
  const accepted = entries.filter((e) => e.status === "accepted");
  const isTeamless = tournament.entry_audience === "players";
  const squads = [
    ...new Set(
      accepted.map((e) => e.squad).filter((s): s is number => s != null),
    ),
  ].sort((a, b) => a - b);
  const entrantDisplays = useEntrantDisplays(
    accepted.map((e) => e.entrant_id),
    tournament.entry_audience,
  );

  const [open, setOpen] = useState(false);
  const [name, setName] = useState("");
  const [startsAt, setStartsAt] = useState("");
  const [sideA, setSideA] = useState("");
  const [sideB, setSideB] = useState("");

  const options = isTeamless
    ? squads.map((s) => ({
        value: String(s),
        label: tournament.squad_labels[String(s)]?.name ?? `Squad ${s + 1}`,
      }))
    : accepted.map((e) => ({
        value: e.entrant_id,
        label: entrantDisplays.get(e.entrant_id)?.name ?? e.entrant_id,
      }));

  const timeError = !startsAt
    ? null
    : isTooFarInPast(startsAt)
      ? `A match can't start more than ${MAX_START_HOURS_IN_PAST} hours in the past`
      : null;

  const canSave =
    name.trim() !== "" &&
    !!startsAt &&
    !timeError &&
    !!sideA &&
    !!sideB &&
    sideA !== sideB;

  const addMatchMutation = useMutation({
    mutationFn: async () => {
      const body: CreateMatchInput = {
        tournament_id: tournament.id,
        match_type: tournament.match_type,
        name: name.trim(),
        description: "",
        starts_at: new Date(startsAt).toISOString(),
        format: tournament.match_format,
        sides: isTeamless
          ? [
              { client_id: "a", tournament_squad: Number(sideA) },
              { client_id: "b", tournament_squad: Number(sideB) },
            ]
          : [
              { client_id: "a", team_id: sideA },
              { client_id: "b", team_id: sideB },
            ],
        invites: [],
      };
      const { data, error } = await fetchClient.POST("/matches", { body });
      if (error || !data)
        throw new Error(
          typeof error === "string" ? error : "Could not add this match",
        );
      return data;
    },
    onSuccess: () => {
      queryClient.invalidateQueries({
        queryKey: ["tournament", tournament.id, "matches"],
      });
      queryClient.invalidateQueries({
        queryKey: ["tournament", tournament.id, "standings"],
      });
      setOpen(false);
      setName("");
      setStartsAt("");
      setSideA("");
      setSideB("");
    },
  });

  return (
    <FormSection
      title="Add match"
      aside={
        !open ? (
          <button
            className="flex items-center gap-1 underline"
            onClick={() => setOpen(true)}
          >
            <Plus className="size-3.5" /> Add
          </button>
        ) : undefined
      }
    >
      {open && (
        <div className={CARD}>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="add-match-name">Name</Label>
            <Input
              id="add-match-name"
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          </div>
          <div className="grid grid-cols-2 gap-3">
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="add-match-side-a">
                {isTeamless ? "Squad A" : "Team A"}
              </Label>
              <select
                id="add-match-side-a"
                className="h-9 rounded-md border bg-background px-2 text-sm"
                value={sideA}
                onChange={(e) => setSideA(e.target.value)}
              >
                <option value="" disabled>
                  Select
                </option>
                {options.map((o) => (
                  <option
                    key={o.value}
                    value={o.value}
                    disabled={o.value === sideB}
                  >
                    {o.label}
                  </option>
                ))}
              </select>
            </div>
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="add-match-side-b">
                {isTeamless ? "Squad B" : "Team B"}
              </Label>
              <select
                id="add-match-side-b"
                className="h-9 rounded-md border bg-background px-2 text-sm"
                value={sideB}
                onChange={(e) => setSideB(e.target.value)}
              >
                <option value="" disabled>
                  Select
                </option>
                {options.map((o) => (
                  <option
                    key={o.value}
                    value={o.value}
                    disabled={o.value === sideA}
                  >
                    {o.label}
                  </option>
                ))}
              </select>
            </div>
          </div>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="add-match-starts-at">Starts</Label>
            <DateTimePicker
              id="add-match-starts-at"
              value={startsAt}
              onChange={setStartsAt}
            />
            {timeError && (
              <p className="text-xs text-destructive">{timeError}</p>
            )}
          </div>
          {addMatchMutation.isError && (
            <p className="text-sm text-destructive">
              {addMatchMutation.error.message}
            </p>
          )}
          <div className="flex gap-2">
            <Button
              disabled={!canSave || addMatchMutation.isPending}
              onClick={() => addMatchMutation.mutate()}
            >
              {addMatchMutation.isPending ? "Adding…" : "Add match"}
            </Button>
            <Button variant="ghost" onClick={() => setOpen(false)}>
              Cancel
            </Button>
          </div>
        </div>
      )}
    </FormSection>
  );
}

function roundLabel(round: number, totalRounds: number): string {
  const roundsFromEnd = totalRounds - round;
  if (roundsFromEnd === 1) return "Final";
  if (roundsFromEnd === 2) return "Semi-final";
  if (roundsFromEnd === 3) return "Quarter-final";
  return `Round ${round + 1}`;
}

function TournamentMatchRow({ match }: { match: TournamentMatchSummary }) {
  const [sideA, sideB] = match.sides;
  const nameA = sideDisplayName(sideA) ?? "Side A";
  const nameB = sideDisplayName(sideB) ?? "Side B";
  const winnerId = match.confirmed_score?.winner_side_id;

  return (
    <Link
      to={`/matches/${match.id}`}
      className="flex items-center justify-between gap-2 border-b py-2.5 text-sm last:border-b-0"
    >
      <span className={winnerId === sideA?.id ? "font-bold" : undefined}>
        {nameA}
      </span>
      <span className="text-xs text-muted-foreground">
        {match.status === "completed"
          ? "FT"
          : match.status === "in_progress"
            ? "Live"
            : "vs"}
      </span>
      <span className={winnerId === sideB?.id ? "font-bold" : undefined}>
        {nameB}
      </span>
    </Link>
  );
}

/** A standings row's `entrant_id` is the `team_id` its match sides carry —
 *  a real team's id, or a teamless tournament's squad team (see
 *  `Team.tournament_id`) — so its display name comes off those sides (the
 *  server fills in `team_name`), the same way `TournamentMatchRow` names them. */
function entrantNames(matches: TournamentMatchSummary[]): Map<string, string> {
  const names = new Map<string, string>();
  for (const match of matches) {
    for (const side of match.sides) {
      const name = sideDisplayName(side);
      if (side.team_id && name && !names.has(side.team_id))
        names.set(side.team_id, name);
    }
  }
  return names;
}

/** A rotating tournament's table: one row per player, since the sides
 *  change every round. Ranked by wins. */
function PlayerStandings({ rows }: { rows: TournamentStandingsRow[] }) {
  // A guest has no account to look up: the server sends their name.
  const names = useEntrantDisplays(
    rows.filter((r) => !r.display_name).map((r) => r.entrant_id),
    "players",
  );
  const ranked = rows.map((r) => ({
    ...r,
    name: r.display_name ?? names.get(r.entrant_id)?.name ?? r.entrant_id,
  }));
  return (
    <StandingsTable
      rows={ranked}
      names={new Map(ranked.map((r) => [r.entrant_id, r.name]))}
      entrantHeading="Player"
    />
  );
}

function StandingsTable({
  rows,
  names,
  entrantHeading = "Entrant",
}: {
  rows: TournamentStandingsRow[];
  names: Map<string, string>;
  entrantHeading?: string;
}) {
  if (rows.length === 0) {
    return (
      <div className={CARD}>
        <p className="py-2 text-center text-sm text-muted-foreground">
          No standings yet.
        </p>
      </div>
    );
  }
  return (
    <div className={CARD}>
      <table className="w-full text-sm">
        <thead>
          <tr className="text-left text-xs text-muted-foreground">
            <th className="pb-1.5">{entrantHeading}</th>
            <th className="pb-1.5 text-center">P</th>
            <th className="pb-1.5 text-center">W</th>
            <th className="pb-1.5 text-center">D</th>
            <th className="pb-1.5 text-center">L</th>
            <th className="pb-1.5 text-right">Pts</th>
          </tr>
        </thead>
        <tbody>
          {rows
            .slice()
            .sort((a, b) => b.points - a.points)
            .map((row) => (
              <tr key={row.entrant_id} className="border-t">
                <td className="truncate py-1.5 font-semibold">
                  {names.get(row.entrant_id) ?? row.entrant_id}
                </td>
                <td className="text-center">{row.played}</td>
                <td className="text-center">{row.won}</td>
                <td className="text-center">{row.drawn}</td>
                <td className="text-center">{row.lost}</td>
                <td className="text-right font-bold">{row.points}</td>
              </tr>
            ))}
        </tbody>
      </table>
    </div>
  );
}

function MaxEntriesEditor({
  current,
  pending,
  error,
  onSave,
}: {
  current: number | null;
  pending: boolean;
  error: string | null;
  onSave: (max: number | null) => void;
}) {
  const [value, setValue] = useState(current?.toString() ?? "");
  const next = value.trim() === "" ? null : Number(value);
  const valid = next === null || (Number.isInteger(next) && next >= 2);
  return (
    <div className="mt-2 flex flex-col gap-1">
      <Label htmlFor="max-entries" className="text-xs">
        Maximum (leave blank for no limit)
      </Label>
      <div className="flex gap-2">
        <Input
          id="max-entries"
          type="number"
          min={2}
          value={value}
          onChange={(e) => setValue(e.target.value)}
        />
        <Button
          size="sm"
          disabled={!valid || next === current || pending}
          onClick={() => onSave(next)}
        >
          Save
        </Button>
      </div>
      {error && <p className="text-xs text-destructive">{error}</p>}
    </div>
  );
}
