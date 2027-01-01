import { useState } from "react";
import {
  useInfiniteQuery,
  useMutation,
  useQueries,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { Link, useNavigate, useParams, useSearchParams } from "react-router-dom";
import { ChevronLeft, MoreHorizontal, Plus, Share, Users } from "lucide-react";
import { fetchClient } from "@/lib/api-client";
import type { components } from "@/types/api";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { DateTimePicker } from "@/components/ui/date-time-picker";
import { Avatar } from "@/components/agon/Avatar";
import {
  GoalsAssistsList,
  MatchTabBar,
} from "@/components/agon/football/FootballMatchView";
import { AddRoundSheet } from "@/components/agon/AddRoundSheet";
import { CARD, FormSection } from "@/components/agon/logmatch/parts";
import {
  MAX_START_HOURS_IN_PAST,
  isTooFarInPast,
} from "@/lib/datetime";
import { shareLink, sideDisplayName } from "@/lib/members";
import { cn } from "@/lib/utils";
import {
  defaultSquadLabel,
  resolveSideColour,
  teamCrestColor,
} from "@/lib/sideColours";
import {
  footballEventSourceFromScore,
  goalContributions,
  sortGoalContributions,
  type GoalContributionEntry,
} from "@/lib/liveScore";
import { TournamentMatchRow } from "@/components/agon/TournamentFixtures";
import {
  CancelledMatches,
  CancelledNotice,
  ChampionBanner,
  EnteredSoFar,
  FirstRound,
  TopScorer,
  TournamentTitle,
  WinningSquad,
} from "@/components/agon/TournamentStates";
import { tournamentResult } from "@/lib/tournamentResult";
import {
  groupMatchesByRound,
  roundLabel,
  listAllTournamentEntries,
  listAllTournamentMatches,
  tournamentEntryAudienceLabel,
  type TournamentEntry,
} from "@/lib/tournaments";
import {
  useEntrantDisplays,
  type EntrantDisplay,
} from "@/pages/TournamentEntriesPage";
import { TournamentJoinBar, hasTournamentJoinBar } from "@/components/agon/TournamentJoinBar";
import { ShareTournamentSheet } from "@/components/agon/ShareJoinSheet";
import { RESULTS_KEEP_MS, resultStaleTime } from "@/lib/resultsCache";
import { useCurrentUserId } from "@/hooks/useCurrentUserId";
import { TournamentWhoCanJoin } from "@/components/agon/TournamentJoinSettings";

type Tournament = components["schemas"]["Tournament"];
type TournamentMatchSummary = components["schemas"]["TournamentMatchSummary"];
type TournamentStandingsRow = components["schemas"]["TournamentStandingsRow"];
type CreateMatchInput = components["schemas"]["CreateMatchInput"];
type Match = components["schemas"]["Match"];
type Team = components["schemas"]["Team"];
type TeamMember = components["schemas"]["TeamMember"];
const TOURNAMENT_TABS = ["players", "rounds", "teams", "matches", "table"] as const;

type TournamentTab = (typeof TOURNAMENT_TABS)[number];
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
  // Finishing a round lands back here on the rounds tab (`?tab=rounds`), with
  // the next round ready to start.
  const [searchParams] = useSearchParams();
  const [shareOpen, setShareOpen] = useState(false);
  // `null` until a tab is picked, which opens on the first tab.
  const [tab, setTab] = useState<TournamentTab | null>(
    TOURNAMENT_TABS.find((t) => t === searchParams.get("tab")) ?? null,
  );
  // `?addRound=1` opens the Add round sheet, as finishing a round does.
  const afterScoring = searchParams.get("addRound") === "1";
  const [addRoundOpen, setAddRoundOpen] = useState(afterScoring);
  const [endOpen, setEndOpen] = useState(false);
  const endMutation = useMutation({
    mutationFn: async () => {
      const { error } = await fetchClient.POST(
        "/tournaments/{tournament_id}/end",
        { params: { path: { tournament_id: tournamentId! } } },
      );
      if (error)
        throw new Error(
          typeof error === "string" ? error : "Could not end the tournament",
        );
    },
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ["tournament", tournamentId] });
      setEndOpen(false);
    },
  });

  const [cancelOpen, setCancelOpen] = useState(false);
  const cancelMutation = useMutation({
    mutationFn: async () => {
      const { error } = await fetchClient.POST(
        "/tournaments/{tournament_id}/cancel",
        { params: { path: { tournament_id: tournamentId! } } },
      );
      if (error)
        throw new Error(
          typeof error === "string" && error
            ? error
            : "Could not cancel the tournament",
        );
    },
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ["tournament", tournamentId] });
      setCancelOpen(false);
    },
  });

  const tournamentQuery = useQuery({
    queryKey: ["tournament", tournamentId],
    enabled: !!tournamentId,
    staleTime: (q) => resultStaleTime(q.state.data?.status),
    gcTime: RESULTS_KEEP_MS,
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
  // A cancelled tournament may or may not have got as far as fixtures.
  const cancelled = tournament?.status === "cancelled";

  // Always fetched, not just pre-start: a manual-generation league's "Add
  // match" picker (below) needs the accepted entrants/squads to choose
  // sides from even once the tournament is under way.
  const entriesQuery = useQuery({
    queryKey: ["tournament", tournamentId, "entries"],
    staleTime: resultStaleTime(tournament?.status),
    gcTime: RESULTS_KEEP_MS,
    enabled: !!tournamentId,
    queryFn: () => listAllTournamentEntries(tournamentId!),
  });

  const matchesQuery = useQuery({
    queryKey: ["tournament", tournamentId, "matches"],
    staleTime: resultStaleTime(tournament?.status),
    gcTime: RESULTS_KEEP_MS,
    enabled: !!tournamentId && (started || cancelled),
    queryFn: () => listAllTournamentMatches(tournamentId!),
  });

  const standingsQuery = useQuery({
    queryKey: ["tournament", tournamentId, "standings"],
    staleTime: resultStaleTime(tournament?.status),
    gcTime: RESULTS_KEEP_MS,
    enabled:
      !!tournamentId &&
      (started || cancelled) &&
      tournament?.format !== "knockout",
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

  const entrantDisplays = useEntrantDisplays(
    (entriesQuery.data ?? [])
      .filter((e) => !e.display_name)
      .map((e) => e.entrant_id),
    tournament?.entry_audience ?? "teams",
  );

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
  // Whatever hadn't finished when a tournament was cancelled won't be played.
  const matches = (matchesQuery.data ?? []).map((m) =>
    cancelled && m.status !== "completed"
      ? { ...m, status: "cancelled" as const }
      : m,
  );
  const isRotating = tournament.format === "rotating";
  const entryCount = tournament.entry_count;
  const canStart = !started && entryCount >= tournament.min_teams;
  const isAdmin = tournament.viewer_role != null;
  const requestCount = entries.filter((e) => e.status === "requested").length;
  const isTeamless = tournament.entry_audience === "players";
  // Admins of a teamless tournament that hasn't started share through the
  // sheet that offers a join link; otherwise the plain page link.
  const canInviteByLink = isAdmin && isTeamless && tournament.status === "open";
  const accepted = entries.filter((e) => e.status === "accepted");
  const open = tournament.status === "open";
  const completed = tournament.status === "completed";
  // Teams and squads are named on their matches; anyone else by their entry.
  const entrantNames = standingsEntrants(matches, entrantDisplays);
  const result = tournamentResult(
    tournament,
    matches,
    standingsQuery.data ?? [],
    (id) => entrantNames.get(id)?.name,
  );
  const unassigned = isTeamless
    ? accepted.filter((e) => e.squad == null).length
    : 0;
  const showTabs = started || (cancelled && matches.length > 0);
  // Once it has started, the people in it are shown in one place: the pool
  // for a rotating tournament, otherwise each team (or squad) with its
  // roster. The last tab is the league table, the bracket, or the wins
  // table, with the tournament's stats under it.
  const orderedTabs: { id: TournamentTab; label: string }[] = isRotating
    ? [
        { id: "players", label: "Players" },
        { id: "rounds", label: "Rounds" },
        { id: "table", label: "Table" },
      ]
    : [
        { id: "teams", label: isTeamless ? "Squads" : "Teams" },
        { id: "matches", label: "Matches" },
        {
          id: "table",
          label: tournament.format === "knockout" ? "Bracket" : "Table",
        },
      ];
  // A finished tournament is about its result: the table (or bracket) comes
  // first and is the tab it opens on, with the people last. A cancelled one
  // opens on its games, to show which were played.
  const tabs = completed
    ? [...orderedTabs].reverse()
    : cancelled
      ? [orderedTabs[1], orderedTabs[2], orderedTabs[0]]
      : orderedTabs;
  const activeTab = tabs.find((x) => x.id === tab)?.id ?? tabs[0].id;
  // What the open tab draws from, so it never reads as empty while loading.
  const tabQueries =
    activeTab === "table"
      ? tournament.format === "knockout"
        ? [matchesQuery]
        : [standingsQuery, matchesQuery]
      : activeTab === "rounds" || activeTab === "matches"
        ? [matchesQuery]
        : [entriesQuery];
  const tabPending = tabQueries.some((q) => q.isPending);
  const tabFailed = tabQueries.some((q) => q.isError && q.data === undefined);
  // Whether a cancelled tournament has tabs depends on its matches.
  const beforeStartPending =
    entriesQuery.isPending || (cancelled && matchesQuery.isPending);

  return (
    <div
      className={cn(
        "mx-auto flex w-full max-w-xl flex-col gap-5 md:max-w-2xl",
        hasTournamentJoinBar(tournament) &&
          "-mb-28 min-h-[calc(100dvh_-_6rem)] md:mb-0 md:min-h-0",
      )}
    >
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
        <div className="flex-1" />
        <button
          type="button"
          aria-label="Share"
          onClick={() =>
            canInviteByLink
              ? setShareOpen(true)
              : shareLink(
                  `${window.location.origin}/tournaments/${tournament.id}`,
                  tournament.name,
                )
          }
          className="flex size-11 items-center justify-center rounded-full text-foreground hover:bg-muted"
        >
          <Share className="size-[18px]" />
        </button>
        {isAdmin && (open || tournament.status === "in_progress") && (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <button
                type="button"
                aria-label="Tournament options"
                className="flex size-11 items-center justify-center rounded-full text-foreground hover:bg-muted"
              >
                <MoreHorizontal className="size-[22px]" />
              </button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-52">
              {isRotating && tournament.status === "in_progress" && (
                <DropdownMenuItem onSelect={() => setEndOpen(true)}>
                  End tournament
                </DropdownMenuItem>
              )}
              <DropdownMenuItem
                className="text-destructive focus:text-destructive"
                onSelect={() => setCancelOpen(true)}
              >
                Cancel tournament
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        )}
      </div>

      <TournamentTitle tournament={tournament} matches={matches} />
      {result && <ChampionBanner result={result} />}
      {cancelled && (
        <CancelledNotice
          played={matches.some((m) => m.status === "completed")}
        />
      )}

      {open && <FirstRound tournament={tournament} />}

      {open && (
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
            {tournament.max_teams != null && (
              <div className="h-2 overflow-hidden rounded-full bg-border">
                <div
                  className="h-full rounded-full bg-primary"
                  style={{
                    width: `${Math.min(100, (100 * entryCount) / tournament.max_teams)}%`,
                  }}
                />
              </div>
            )}
            <p className="text-xs text-muted-foreground">
              {isAdmin && unassigned > 0
                ? `${unassigned} ${unassigned === 1 ? "player still needs" : "players still need"} a squad`
                : `Needs at least ${tournament.min_teams} to start.`}
            </p>
            {isAdmin && (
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
          {isAdmin && isTeamless && !isRotating && (
            <Button asChild size="lg" variant="outline">
              <Link to={`/tournaments/${tournament.id}/entries`}>
                Assign squads
              </Link>
            </Button>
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

      {(open || cancelled) && !showTabs && beforeStartPending && <Loading />}

      {isRotating && open && !beforeStartPending && (
        <PoolSection tournament={tournament} pool={accepted} />
      )}
      {!isRotating && !beforeStartPending && (open || (cancelled && matches.length === 0)) && (
        <EnteredSoFar
          tournament={tournament}
          entries={accepted}
          displays={entrantDisplays}
        />
      )}
      {isRotating && !beforeStartPending && cancelled && matches.length === 0 && (
        <PoolSection tournament={tournament} pool={accepted} />
      )}

      {showTabs && (
        <>
          <MatchTabBar tabs={tabs} value={activeTab} onChange={setTab} />

          {tabPending ? (
            <Loading />
          ) : tabFailed ? (
            <p className="py-2 text-center text-sm text-destructive">
              Couldn't load this. Pull down to try again.
            </p>
          ) : (
            <>
          {activeTab === "players" && (
            <PoolSection
              tournament={tournament}
              pool={entries.filter((e) => e.status === "accepted")}
            />
          )}

          {activeTab === "teams" && (
            <SquadsTab
              tournament={tournament}
              entries={entries.filter((e) => e.status === "accepted")}
              entrantDisplays={entrantDisplays}
            />
          )}

          {(activeTab === "rounds" || activeTab === "matches") && (
            <>
              {cancelled ? (
                <CancelledMatches
                  matches={matches}
                  renderPlayed={(m) => (
                    <TournamentMatchRow
                      key={m.id}
                      match={m}
                      rules={{ match_type: tournament.match_type, format: tournament.match_format }}
                    />
                  )}
                />
              ) : (
                <FixturesList tournament={tournament} matches={matches} />
              )}
              {isRotating && tournament.status === "in_progress" && isAdmin && (
                <Button className="h-12" onClick={() => setAddRoundOpen(true)}>
                  <Plus className="size-4" /> Add round
                </Button>
              )}
              {tournament.format === "league" &&
                tournament.status === "in_progress" &&
                (tournament.generation as TournamentGenerationInput | undefined)
                  ?.type === "Manual" && (
                  <AddTournamentMatchSection
                    tournament={tournament}
                    entries={entriesQuery.data ?? []}
                  />
                )}
            </>
          )}

          {activeTab === "table" && (
            <>
              {tournament.format === "league" && (
                <StandingsTable
                  title={completed ? "Final table" : "Table"}
                  rows={standingsQuery.data ?? []}
                  entrants={entrantNames}
                  highlight={result?.entrantIds}
                />
              )}
              {isRotating && (
                <PlayerStandings
                  title={completed ? "Final table" : "Wins by player"}
                  rows={standingsQuery.data ?? []}
                />
              )}
              {tournament.format === "knockout" && (
                <FixturesList
                  tournament={tournament}
                  matches={matches}
                  finalFirst={completed}
                />
              )}
              {tournament.match_type === "football" && (
                <TournamentGoalsAssists
                  matches={matches}
                  topScorer={completed}
                />
              )}
              {completed && isTeamless && !isRotating && result?.entrantIds.length === 1 && (
                <WinningSquad
                  squadTeamId={result.entrantIds[0]}
                  entries={accepted}
                  displays={entrantDisplays}
                />
              )}
            </>
          )}
            </>
          )}
        </>
      )}

      {isRotating && tournament.status === "in_progress" && isAdmin && (
        <>
          <AddRoundSheet
            tournament={tournament}
            rounds={matches}
            pool={entries.filter((e) => e.status === "accepted")}
            standings={standingsQuery.data ?? []}
            open={addRoundOpen}
            onOpenChange={setAddRoundOpen}
            afterScoring={afterScoring}
            onEnd={() => {
              setAddRoundOpen(false);
              setEndOpen(true);
            }}
          />
          <Dialog open={endOpen} onOpenChange={setEndOpen}>
            <DialogContent>
              <DialogHeader>
                <DialogTitle>End this tournament?</DialogTitle>
                <DialogDescription>
                  No more rounds can be added. The table is final and the
                  tournament moves to Completed. Rounds already played keep
                  their scores.
                </DialogDescription>
              </DialogHeader>
              {endMutation.isError && (
                <p className="text-sm text-destructive">
                  {endMutation.error.message}
                </p>
              )}
              <DialogFooter>
                <Button variant="outline" onClick={() => setEndOpen(false)}>
                  Keep going
                </Button>
                <Button
                  variant="destructive"
                  disabled={endMutation.isPending}
                  onClick={() => endMutation.mutate()}
                >
                  {endMutation.isPending ? "Ending…" : "End tournament"}
                </Button>
              </DialogFooter>
            </DialogContent>
          </Dialog>
        </>
      )}

      <Dialog open={cancelOpen} onOpenChange={setCancelOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Cancel this tournament?</DialogTitle>
            <DialogDescription>
              {open
                ? "It won't start, and nobody else can enter."
                : "Games that haven't finished are cancelled. Results already played are kept."}{" "}
              This can't be undone.
            </DialogDescription>
          </DialogHeader>
          {cancelMutation.isError && (
            <p className="text-sm text-destructive">
              {cancelMutation.error.message}
            </p>
          )}
          <DialogFooter>
            <Button variant="outline" onClick={() => setCancelOpen(false)}>
              Keep it
            </Button>
            <Button
              variant="destructive"
              disabled={cancelMutation.isPending}
              onClick={() => cancelMutation.mutate()}
            >
              {cancelMutation.isPending ? "Cancelling…" : "Cancel tournament"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <TournamentJoinBar tournament={tournament} />
      {canInviteByLink && (
        <ShareTournamentSheet
          tournament={tournament}
          open={shareOpen}
          onOpenChange={setShareOpen}
        />
      )}
    </div>
  );
}

function SquadsTab({
  tournament,
  entries,
  entrantDisplays,
}: {
  tournament: Tournament
  entries: TournamentEntry[]
  entrantDisplays: Map<string, EntrantDisplay>
}) {
  if (tournament.entry_audience === 'players') {
    const highestSquad = entries.reduce((max, e) => (e.squad != null ? Math.max(max, e.squad) : max), -1)
    const squadCount = highestSquad + 1
    const unassigned = entries.filter((e) => e.squad == null)

    if (squadCount === 0) {
      return (
        <div className={CARD}>
          <p className="py-2 text-center text-sm text-muted-foreground">No squads yet.</p>
        </div>
      )
    }

    return (
      <div className="flex flex-col gap-3.5">
        {Array.from({ length: squadCount }, (_, i) => {
          const label = tournament.squad_labels[String(i)] ?? defaultSquadLabel(i)
          const members = entries.filter((e) => e.squad === i)
          return (
            <SquadCard
              key={i}
              name={label.name}
              colour={label.colour}
              entries={members}
              entrantDisplays={entrantDisplays}
            />
          )
        })}
        {unassigned.length > 0 && (
          <SquadCard
            name="Unassigned"
            entries={unassigned}
            entrantDisplays={entrantDisplays}
          />
        )}
      </div>
    )
  }

  // Team audience: each entry's `entrant_id` is a team id — show its crest
  // colour and its actual roster, fetched via `GET /teams/{id}/members`.
  if (entries.length === 0) {
    return (
      <div className={CARD}>
        <p className="py-2 text-center text-sm text-muted-foreground">No teams have joined yet.</p>
      </div>
    )
  }

  return (
    <div className="flex flex-col gap-3.5">
      {entries.map((entry) => (
        <TeamSquadCard key={entry.entrant_id} teamId={entry.entrant_id} display={entrantDisplays.get(entry.entrant_id)} />
      ))}
    </div>
  )
}

function SquadCard({
  name,
  colour,
  entries,
  entrantDisplays,
}: {
  name: string
  colour?: string
  entries: TournamentEntry[]
  entrantDisplays: Map<string, EntrantDisplay>
}) {
  return (
    <section className="flex flex-col overflow-hidden rounded-[20px] border bg-card">
      <div className="flex items-center gap-2.5 border-b px-4 py-3">
        <span
          className="size-3 shrink-0 rounded-sm"
          style={{ background: colour ?? '#94A3B8' }}
          aria-hidden
        />
        <span className="flex-1 truncate font-display text-base font-bold">{name}</span>
        <span className="text-xs text-muted-foreground">
          {entries.length} {entries.length === 1 ? 'player' : 'players'}
        </span>
      </div>
      {entries.length === 0 && <p className="px-4 py-4 text-sm text-muted-foreground">No players yet.</p>}
      {entries.map((entry) => {
        const display = entrantDisplays.get(entry.entrant_id)
        const playerName = display?.name ?? entry.entrant_id
        return (
          <div key={entry.entrant_id} className="flex items-center gap-2.5 px-4 py-2.5">
            <Avatar name={playerName} imageUrl={display?.imageUrl} size="md" />
            <span className="truncate text-sm font-medium">{playerName}</span>
          </div>
        )
      })}
    </section>
  )
}

/** A team entrant's card: fetches the team itself (for its crest) and the
 *  first page of its members (same pagination posture as `TeamPage`'s own
 *  members list — a squad-sized team fits in one page). */
function TeamSquadCard({ teamId, display }: { teamId: string; display: EntrantDisplay | undefined }) {
  const teamQuery = useQuery({
    queryKey: ['team', teamId],
    queryFn: async (): Promise<Team> => {
      const { data, error } = await fetchClient.GET('/teams/{team_id}', {
        params: { path: { team_id: teamId } },
      })
      if (error || !data) throw new Error('Failed to load team')
      return data
    },
  })

  const membersQuery = useInfiniteQuery({
    queryKey: ['team-members', teamId],
    initialPageParam: undefined as string | undefined,
    queryFn: async ({ pageParam }) => {
      const { data, error } = await fetchClient.GET('/teams/{team_id}/members', {
        params: { path: { team_id: teamId }, query: { cursor: pageParam, limit: 50 } },
      })
      if (error || !data) throw new Error('Failed to load members')
      return data
    },
    getNextPageParam: (lastPage) => lastPage.next_cursor ?? undefined,
  })

  const team = teamQuery.data
  const name = team?.name ?? display?.name ?? teamId
  const members: TeamMember[] = membersQuery.data?.pages.flatMap((p) => p.items) ?? []

  return (
    <section className="flex flex-col overflow-hidden rounded-[20px] border bg-card">
      <div className="flex items-center gap-2.5 border-b px-4 py-3">
        <span
          className="size-3 shrink-0 rounded-sm"
          style={{ background: resolveSideColour({ team_id: teamId }) ?? teamCrestColor(teamId) }}
          aria-hidden
        />
        <Avatar name={name} imageUrl={team?.logo?.image_url ?? display?.imageUrl} size="md" />
        <span className="flex-1 truncate font-display text-base font-bold">{name}</span>
        <span className="text-xs text-muted-foreground">
          {members.length} {members.length === 1 ? 'player' : 'players'}
        </span>
      </div>
      {membersQuery.isLoading && <p className="px-4 py-4 text-sm text-muted-foreground">Loading…</p>}
      {!membersQuery.isLoading && members.length === 0 && (
        <p className="px-4 py-4 text-sm text-muted-foreground">No players yet.</p>
      )}
      {members.map((member) => (
        <div key={member.member.id} className="flex items-center gap-2.5 px-4 py-2.5">
          <Avatar
            name={member.member.type === 'External' ? member.member.display_name : member.member.name}
            imageUrl={member.member.type === 'User' ? member.member.avatar_url : undefined}
            size="md"
          />
          <span className="truncate text-sm font-medium">
            {member.member.type === 'External' ? member.member.display_name : member.member.name}
          </span>
        </div>
      ))}
      {membersQuery.hasNextPage && (
        <button
          type="button"
          className="px-4 py-2.5 text-left text-sm font-semibold text-muted-foreground hover:text-foreground"
          onClick={() => membersQuery.fetchNextPage()}
        >
          Load more
        </button>
      )}
    </section>
  )
}


/** Every fixture, grouped by round: a knockout's bracket, a league's
 *  matchdays, or a rotating tournament's rounds. */
function FixturesList({
  tournament,
  matches,
  finalFirst = false,
}: {
  tournament: Tournament;
  matches: TournamentMatchSummary[];
  /** A finished bracket reads from the final back, with the final ringed. */
  finalFirst?: boolean;
}) {
  const rounds = groupMatchesByRound(matches);
  if (finalFirst) rounds.reverse();
  return (
    <div className="flex flex-col gap-4">
      {rounds.map(([round, roundMatches], index) => (
        <div key={round} className="flex flex-col gap-2">
          <h3 className="px-1 text-xs font-bold uppercase text-muted-foreground">
            {tournament.format === "knockout"
              ? roundLabel(round, new Set(matches.map((m) => m.round)).size)
              : tournament.format === "rotating"
                ? `Round ${round + 1}`
                : `Matchday ${round + 1}`}
          </h3>
          {roundMatches.map((match) => (
            <div
              key={match.id}
              className={cn(
                "flex flex-col",
                finalFirst && index === 0 && "rounded-[20px] ring-2 ring-warning",
              )}
            >
              <TournamentMatchRow
                match={match}
                rules={{ match_type: tournament.match_type, format: tournament.match_format }}
              />
            </div>
          ))}
        </div>
      ))}
      {matches.length === 0 && (
        <p className="py-2 text-center text-sm text-muted-foreground">
          No matches yet.
        </p>
      )}
    </div>
  );
}

/**
 * Goal and assist totals across the tournament's matches, shown with the
 * same leaderboard as a single match. Each match's full detail is fetched
 * (the summary list carries no events) and its contributions are merged by
 * the player's Agon user id, or their name for a guest, because a match's
 * own player ids don't carry across matches. Football only: the other
 * sports have no flat event list to total.
 */
function TournamentGoalsAssists({
  matches,
  topScorer = false,
}: {
  matches: TournamentMatchSummary[];
  topScorer?: boolean;
}) {
  const matchQueries = useQueries({
    queries: matches.map((m) => ({
      queryKey: ["match", m.id],
      staleTime: resultStaleTime(m.status),
      gcTime: RESULTS_KEEP_MS,
      queryFn: async (): Promise<Match> => {
        const { data, error } = await fetchClient.GET("/matches/{match_id}", {
          params: { path: { match_id: m.id } },
        });
        if (error || !data) throw new Error("Failed to load match");
        return data;
      },
    })),
  });
  if (matchQueries.some((q) => q.isLoading)) {
    return <Loading />;
  }
  const byIdentity = new Map<string, GoalContributionEntry>();
  for (const match of matchQueries
    .map((q) => q.data)
    .filter((m): m is Match => !!m)) {
    const detail = footballEventSourceFromScore(
      match.confirmed_score?.score ?? match.pending_score?.score,
    );
    if (!detail) continue;
    for (const entry of goalContributions(
      detail.goals,
      match,
      detail.players,
    )) {
      const identity = entry.userId ?? entry.name;
      const existing = byIdentity.get(identity);
      if (existing) {
        existing.goals += entry.goals;
        existing.assists += entry.assists;
      } else {
        byIdentity.set(identity, { ...entry });
      }
    }
  }
  const rows = sortGoalContributions([...byIdentity.values()], "goals");
  // Named only when one player is clearly ahead.
  const [best, next] = rows;
  const clear =
    best &&
    best.goals > 0 &&
    (!next || next.goals < best.goals || next.assists < best.assists);
  const bestSide = matchQueries
    .flatMap((q) => q.data?.sides ?? [])
    .find((side) => side.id === best?.side_id);
  return (
    <>
      {topScorer && clear && (
        <TopScorer
          row={best}
          sideName={bestSide && (sideDisplayName(bestSide) ?? undefined)}
        />
      )}
      <GoalsAssistsList rows={rows} />
    </>
  );
}

function Loading() {
  return (
    <div
      className="h-40 animate-pulse rounded-2xl border bg-card"
      role="status"
      aria-label="Loading"
    />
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

/** A standings row's `entrant_id` is the `team_id` its match sides carry —
 *  a real team's id, or a teamless tournament's squad team (see
 *  `Team.tournament_id`) — so its display name comes off those sides (the
 *  server fills in `team_name`), the same way `TournamentMatchRow` names them. */
/** Each team's name and crest for the league table: its entry's display
 *  when it has one, else the name it carries on its matches (a teamless
 *  tournament's squads have no team to look up). */
function standingsEntrants(
  matches: TournamentMatchSummary[],
  displays: Map<string, EntrantDisplay>,
): Map<string, EntrantDisplay> {
  const entrants = new Map(displays);
  for (const match of matches) {
    for (const side of match.sides) {
      const name = sideDisplayName(side);
      if (side.team_id && name && !entrants.has(side.team_id))
        entrants.set(side.team_id, {
          name,
          imageUrl: side.team_logo?.image_url,
        });
    }
  }
  return entrants;
}

/** A rotating tournament's table: one row per player, since the sides
 *  change every round. Ranked by wins. */
function PlayerStandings({
  title,
  rows,
}: {
  title: string;
  rows: TournamentStandingsRow[];
}) {
  const viewerId = useCurrentUserId();
  // A guest has no account to look up: the server sends their name.
  const displays = useEntrantDisplays(
    rows.filter((r) => !r.display_name).map((r) => r.entrant_id),
    "players",
  );
  const entrants = new Map<string, EntrantDisplay>(
    rows.map((r) => {
      const display = displays.get(r.entrant_id);
      return [
        r.entrant_id,
        {
          name: r.display_name ?? display?.name ?? "…",
          imageUrl: display?.imageUrl,
        },
      ];
    }),
  );
  return (
    <StandingsTable
      title={title}
      rows={rows}
      entrants={entrants}
      viewerId={viewerId}
      winRate
    />
  );
}

/** Standings with each entrant's place, and crest or profile picture beside
 *  its name. */
function StandingsTable({
  title,
  rows,
  entrants,
  viewerId,
  winRate = false,
  highlight,
}: {
  title: string;
  rows: TournamentStandingsRow[];
  entrants: Map<string, EntrantDisplay>;
  /** The viewer's own row, which reads "You". */
  viewerId?: string;
  /** Ranks by wins and ends on the share of games won, in place of losses and
   *  points, with draws shown only once there is one. */
  winRate?: boolean;
  highlight?: string[];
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
  type Row = TournamentStandingsRow;
  const showDrawn = !winRate || rows.some((r) => r.drawn > 0);
  const columns: { title: string; value: (row: Row) => string | number }[] = [
    { title: "P", value: (r) => r.played },
    { title: "W", value: (r) => r.won },
    ...(showDrawn ? [{ title: "D", value: (r: Row) => r.drawn }] : []),
    ...(winRate
      ? [
          {
            title: "%",
            value: (r: Row) =>
              r.played ? Math.round((100 * r.won) / r.played) : 0,
          },
        ]
      : [
          { title: "L", value: (r: Row) => r.lost },
          { title: "PTS", value: (r: Row) => r.points },
        ]),
  ];
  const points = (r: Row) => (winRate ? 0 : r.points);
  // Rows level on points and wins share a place.
  const place = (row: Row) =>
    1 +
    rows.filter(
      (o) =>
        points(o) > points(row) ||
        (points(o) === points(row) && o.won > row.won),
    ).length;
  const nameOf = (id: string) => entrants.get(id)?.name ?? id;
  const sorted = rows
    .slice()
    .sort(
      (a, b) =>
        points(b) - points(a) ||
        b.won - a.won ||
        a.played - b.played ||
        nameOf(a.entrant_id)
          .toLowerCase()
          .localeCompare(nameOf(b.entrant_id).toLowerCase()) ||
        a.entrant_id.localeCompare(b.entrant_id),
    );
  // A league has more columns, so they're narrower to leave room for names.
  const width = columns.length > 3 ? "w-6" : "w-8";
  return (
    <table className="block rounded-2xl border bg-card px-1 py-2">
      <caption className="sr-only">{title}</caption>
      <thead className="block">
        <tr className="flex gap-2 px-2.5 pb-1 text-[11px] font-bold uppercase tracking-wide text-muted-foreground">
          <th className="min-w-0 flex-1 text-left">{title}</th>
          {columns.map((c) => (
            <th key={c.title} className={cn(width, "text-right")}>
              {c.title}
            </th>
          ))}
        </tr>
      </thead>
      <tbody className="flex flex-col gap-0.5">
        {sorted.map((row) => {
          const entrant = entrants.get(row.entrant_id);
          const name = nameOf(row.entrant_id);
          const isViewer = row.entrant_id === viewerId;
          return (
            <tr
              key={row.entrant_id}
              className={cn(
                "flex items-center gap-2 rounded-[10px] px-2.5 py-2",
                isViewer && "bg-primary/10",
                highlight?.includes(row.entrant_id) && "bg-warning/15",
              )}
            >
              <td className="flex min-w-0 flex-1 items-center gap-2">
                <span className="w-3.5 shrink-0 text-[13px] font-bold text-muted-foreground">
                  {place(row)}
                </span>
                <Avatar name={name} imageUrl={entrant?.imageUrl} size="sm" />
                <span className="truncate text-[15px] font-bold">
                  {isViewer ? "You" : name}
                </span>
              </td>
              {columns.map((c, col) => (
                <td
                  key={c.title}
                  className={cn(
                    width,
                    "text-right",
                    col === columns.length - 1
                      ? "text-[15px] font-extrabold"
                      : "text-[13px] text-muted-foreground",
                  )}
                >
                  {c.value(row)}
                </td>
              ))}
            </tr>
          );
        })}
      </tbody>
    </table>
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
