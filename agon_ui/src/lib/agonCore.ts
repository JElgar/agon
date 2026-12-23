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
  foldEvents as rawFoldEvents,
  scopes as rawScopes,
  type FoldInput,
  type FoldOutput,
  type Level,
  type Method,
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
  Badminton: 'badminton',
  Squash: 'squash',
  TableTennis: 'table_tennis',
}

/** The score after `events`, starting from `score`, in the API's own shape.
 *  The API folds with the same code, so this is what it will answer once it
 *  has the events. */
export async function applyLiveEvents(
  match: { sides: { id: string }[]; format?: unknown },
  score: Score | null,
  events: { occurred_at: string; event: LiveEvent }[],
): Promise<Score | null> {
  const sport = events[0]?.event.sport
  if (!sport) return score
  // A result entered by hand can be of another type, which a live log
  // replaces rather than continues.
  const from = score?.type === sport ? score : undefined
  const input = { sport: CORE_SPORT[sport], score: from, events, format: match.format ?? undefined }
  const output = await foldEvents(
    input as unknown as FoldInput,
    match.sides.map((side) => side.id),
  )
  const players = from && 'players' in from ? from.players : {}
  return { type: sport, players, ...(toPlain(output.score) as object) } as Score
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
