/**
 * The browser's door into `agon_core` (Rust, compiled to wasm by
 * `npm run build:wasm` from `agon_core_wasm`). The wasm module is loaded
 * once, on first use, so pages that never call into it don't pay for it.
 *
 * Every type here is generated from the Rust structs (`agon_core`'s `wasm`
 * feature derives them with tsify into the package's `.d.ts`) — nothing is
 * hand-copied. Values cross as plain JS objects; an optional Rust field is
 * `T | undefined` on this side.
 */
import init, {
  autoAssign as rawAutoAssign,
  foldEach as rawFoldEach,
  foldEvents as rawFoldEvents,
  reconcileEvents as rawReconcileEvents,
  scopes as rawScopes,
  type FoldInput,
  type FoldOutput,
  type Level,
  type Method,
  type Overlapping,
  type PlanInput,
  type PlanOutput,
  type PlanPlayer,
  type PlannedPlayer,
  type PlannedSide,
  type Scope,
  type ScopeInfo,
  type Signal,
  type Verdict,
} from '@/wasm/agon_core/agon_core_wasm'
import type { components } from '@/types/api'

export type {
  FoldInput,
  FoldOutput,
  Overlapping,
  PlanInput,
  PlanOutput,
  PlanPlayer,
  PlannedPlayer,
  PlannedSide,
  ScopeInfo,
}
export type AutoAssignMethod = Method
export type AutoAssignScope = Scope
export type PlayerLevel = Level
export type StrengthSignal = Signal
export type BalanceVerdict = Verdict

let ready: Promise<unknown> | null = null

/** Load (once) and initialise the wasm module. */
export function loadAgonCore(): Promise<unknown> {
  ready ??= init().catch((error: unknown) => {
    ready = null
    throw error
  })
  return ready
}

/** Split a pool into sides. Rejects with a readable message for a pool
 *  that doesn't fit the sides' caps. */
export async function autoAssign(input: PlanInput): Promise<PlanOutput> {
  await loadAgonCore()
  return rawAutoAssign(input)
}

/** Fold a sport's ordered live-event log into its score and winner, with
 *  the same code the API runs. `sideIds` are the match's own sides. */
export async function foldEvents(input: FoldInput, sideIds: string[]): Promise<FoldOutput> {
  await loadAgonCore()
  return rawFoldEvents(input, sideIds)
}

type Score = components['schemas']['Score']
type LiveEvent = components['schemas']['LiveEventInput']

/** Each live-scored sport's name in the API, and in the core. */
const CORE_SPORT: Record<LiveEvent['sport'], FoldInput['sport']> = {
  Football: 'football',
  Cricket: 'cricket',
  Netball: 'netball',
  Tennis: 'tennis',
  Padel: 'padel',
  Badminton: 'badminton',
  Squash: 'squash',
  TableTennis: 'table_tennis',
}

type FoldMatch = { sides: { id: string }[]; format?: unknown }
type TimedLiveEvent = { occurred_at: string; event: LiveEvent }

function foldInput(match: FoldMatch, sport: LiveEvent['sport'], events: TimedLiveEvent[], score?: Score): FoldInput {
  return { sport: CORE_SPORT[sport], score, events, format: match.format ?? undefined } as unknown as FoldInput
}

/** The score after `events`, starting from `score`, in the API's own shape.
 *  The API folds with the same code, so this is what it will answer once it
 *  has the events. */
export async function applyLiveEvents(
  match: FoldMatch,
  score: Score | null,
  events: TimedLiveEvent[],
): Promise<Score | null> {
  const sport = events[0]?.event.sport
  if (!sport) return score
  // A result entered by hand can be of another type, which a live log
  // replaces rather than continues.
  const from = score?.type === sport ? score : undefined
  const output = await foldEvents(
    foldInput(match, sport, events, from),
    match.sides.map((side) => side.id),
  )
  const players = from && 'players' in from ? from.players : {}
  return { type: sport, players, ...(toPlain(output.score) as object) } as Score
}

/** The score after each event of a whole log, in the API's own shape. */
export async function scoreAfterEach(match: FoldMatch, events: TimedLiveEvent[]): Promise<Score[]> {
  const sport = events[0]?.event.sport
  if (!sport) return []
  await loadAgonCore()
  const outputs = rawFoldEach(
    foldInput(match, sport, events),
    match.sides.map((side) => side.id),
  )
  return outputs.map(({ score }) => ({ type: sport, players: {}, ...(toPlain(score) as object) }) as Score)
}

/** What was recorded in both `ours` and `theirs`, when neither scorer had seen
 *  the other's. Call it after `loadAgonCore`. */
export function reconcileEvents(ours: TimedLiveEvent[], theirs: TimedLiveEvent[]): Overlapping[] {
  if (!ours.length || !theirs.length) return []
  const input = (events: TimedLiveEvent[]) => foldInput({ sides: [] }, events[0].event.sport, events)
  return rawReconcileEvents(input(ours), input(theirs))
}

/** Rust maps cross as `Map`s; the API sends them as objects. */
function toPlain(value: unknown): unknown {
  if (value instanceof Map) {
    return Object.fromEntries(Array.from(value, ([key, v]) => [key, toPlain(v)]))
  }
  if (Array.isArray(value)) return value.map(toPlain)
  if (value && typeof value === 'object') {
    return Object.fromEntries(Object.entries(value).map(([key, v]) => [key, toPlain(v)]))
  }
  return value
}

/** Every scope an app can be approved for, with the wording a consent
 *  screen shows: the table the API enforces. */
export async function scopeInfos(): Promise<ScopeInfo[]> {
  await loadAgonCore()
  return rawScopes()
}

/** A fresh seed that's an exact integer in both JS and Rust. */
export function newSeed(): number {
  return Math.floor(Math.random() * 2 ** 31)
}
