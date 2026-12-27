import type { components } from './api'

type Models = components['schemas']

// openapi-typescript uses Omit on the nested union and drops its kind.
// Keep each sport paired with its own generated event variants.
type Sport = Models['LiveEventInput']['sport']
export type ScoringInput = {
  [S in Sport]: { sport: S } & Models[`${S}LiveEvent`]
}[Sport]

type WithEvent<T> = Omit<T, 'event'> & { event: ScoringInput }
export type NewScoringEvent = WithEvent<Models['NewLiveEventInput']>
export type ScoringEvent = WithEvent<Models['LiveEvent']>
export type Snapshot = Models['LiveScoreSnapshot']
