import { useEffect, useState } from 'react'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import type { MatchType } from '@/lib/sports'
import {
  DEFAULT_CRICKET_FORMAT,
  DEFAULT_FOOTBALL_FORMAT,
  DEFAULT_NETBALL_FORMAT,
  type CricketFormat,
  type FootballFormat,
  type MatchFormat,
  type NetballFormat,
} from '@/lib/matchFormat'
import { hasSets, type RacketFormat } from '@/lib/racket'
import { cn } from '@/lib/utils'

/**
 * A labelled number field, small enough to sit a few to a row.
 *
 * Keeps its own text buffer instead of rendering `value` directly: for
 * required fields, the caller's `onChange` immediately falls back to a
 * default when passed `undefined`, which would otherwise re-fill the input
 * on every keystroke and make it impossible to clear before typing a
 * replacement. The buffer lets the field sit empty while being edited and
 * only reconciles with the caller (defaulting if still empty) on blur.
 */
export function NumberField({
  label,
  value,
  onChange,
  min = 0,
  placeholder,
}: {
  label: string
  value: number | undefined
  onChange: (value: number | undefined) => void
  min?: number
  placeholder?: string
}) {
  const [text, setText] = useState(value?.toString() ?? '')

  useEffect(() => {
    setText(value?.toString() ?? '')
  }, [value])

  return (
    <div className="flex flex-col gap-1">
      <Label className="text-xs text-muted-foreground">{label}</Label>
      <Input
        type="number"
        min={min}
        inputMode="numeric"
        value={text}
        placeholder={placeholder}
        onChange={(e) => {
          setText(e.target.value)
          const n = Number(e.target.value)
          if (e.target.value !== '' && Number.isFinite(n)) onChange(n)
        }}
        onBlur={() => {
          if (text === '') onChange(undefined)
        }}
      />
    </div>
  )
}

function ToggleRow({
  label,
  checked,
  onChange,
}: {
  label: string
  checked: boolean
  onChange: (checked: boolean) => void
}) {
  return (
    <div className="flex items-center justify-between py-1">
      <Label className="text-sm">{label}</Label>
      <Switch aria-label={label} checked={checked} onCheckedChange={onChange} />
    </div>
  )
}

export function FootballFields({
  value,
  onChange,
}: {
  value: FootballFormat
  onChange: (value: FootballFormat) => void
}) {
  return (
    <div className="flex flex-col gap-3">
      <div className="grid grid-cols-2 gap-2">
        <NumberField
          label="Half length (min)"
          value={value.half_length_minutes}
          onChange={(v) => onChange({ ...value, half_length_minutes: v ?? 0 })}
        />
        <NumberField
          label="Halves"
          value={value.num_halves}
          onChange={(v) => onChange({ ...value, num_halves: v ?? 0 })}
        />
      </div>
      <ToggleRow
        label="Extra time if level"
        checked={value.extra_time}
        onChange={(extra_time) => onChange({ ...value, extra_time })}
      />
      {value.extra_time && (
        <NumberField
          label="Extra-time half length (min)"
          value={value.extra_time_half_length_minutes}
          onChange={(v) => onChange({ ...value, extra_time_half_length_minutes: v })}
        />
      )}
      <ToggleRow
        label="Penalty shootout if still level"
        checked={value.penalties}
        onChange={(penalties) => onChange({ ...value, penalties })}
      />
    </div>
  )
}

export function CricketFields({
  value,
  onChange,
}: {
  value: CricketFormat
  onChange: (value: CricketFormat) => void
}) {
  return (
    <div className="flex flex-col gap-3">
      <div className="grid grid-cols-2 gap-2">
        <NumberField
          label="Overs per innings"
          value={value.overs_per_innings ?? undefined}
          placeholder="Unlimited"
          onChange={(v) => onChange({ ...value, overs_per_innings: v })}
        />
        <NumberField
          label="Innings per side"
          value={value.innings_per_side}
          min={1}
          onChange={(v) => onChange({ ...value, innings_per_side: v ?? 1 })}
        />
      </div>
      <div className="grid grid-cols-2 gap-2">
        <NumberField
          label="Balls per over"
          value={value.balls_per_over}
          min={1}
          onChange={(v) => onChange({ ...value, balls_per_over: v ?? 6 })}
        />
      </div>
      <div className="grid grid-cols-2 gap-2">
        <NumberField
          label="No-ball penalty (runs)"
          value={value.no_ball_penalty_runs}
          min={1}
          onChange={(v) => onChange({ ...value, no_ball_penalty_runs: v ?? 1 })}
        />
        <NumberField
          label="Wide penalty (runs)"
          value={value.wide_penalty_runs}
          min={1}
          onChange={(v) => onChange({ ...value, wide_penalty_runs: v ?? 1 })}
        />
      </div>
      <ToggleRow
        label="Wide costs an extra ball"
        checked={value.wide_is_extra_ball}
        onChange={(wide_is_extra_ball) => onChange({ ...value, wide_is_extra_ball })}
      />
      <ToggleRow
        label="No-ball costs an extra ball"
        checked={value.no_ball_is_extra_ball}
        onChange={(no_ball_is_extra_ball) => onChange({ ...value, no_ball_is_extra_ball })}
      />
      <ToggleRow
        label="Free hit after a no-ball"
        checked={value.free_hit_after_no_ball}
        onChange={(free_hit_after_no_ball) => onChange({ ...value, free_hit_after_no_ball })}
      />
    </div>
  )
}

export function NetballFields({
  value,
  onChange,
}: {
  value: NetballFormat
  onChange: (value: NetballFormat) => void
}) {
  return (
    <div className="flex flex-col gap-3">
      <div className="grid grid-cols-2 gap-2">
        <NumberField
          label="Quarters"
          value={value.num_quarters}
          min={1}
          onChange={(v) => onChange({ ...value, num_quarters: v ?? 4 })}
        />
        <NumberField
          label="Quarter length (min)"
          value={value.quarter_length_minutes}
          min={1}
          onChange={(v) => onChange({ ...value, quarter_length_minutes: v ?? 15 })}
        />
      </div>
      <ToggleRow
        label="Two-point zone (Fast5/Power Play)"
        checked={value.two_point_zone}
        onChange={(two_point_zone) => onChange({ ...value, two_point_zone })}
      />
      <ToggleRow
        label="Extra time if level"
        checked={value.extra_time}
        onChange={(extra_time) => onChange({ ...value, extra_time })}
      />
    </div>
  )
}

const chip = (selected: boolean) =>
  cn(
    'h-9 rounded-full border px-3 text-sm transition-colors',
    selected ? 'border-foreground bg-foreground font-bold text-background' : 'border-input bg-card font-semibold',
  )

/** The fields of a racket sport's format: games, and the sets they may make
 *  up. */
export function RacketFields({
  value,
  onChange,
}: {
  value: RacketFormat
  onChange: (value: RacketFormat) => void
}) {
  const inSets = hasSets(value)
  const tennisGame = value.points_per_game === 4
  const deuce = [
    { label: 'Advantage', cap: undefined },
    { label: 'Golden point', cap: 4 },
    { label: 'Star point', cap: 6 },
  ]

  const setSets = (on: boolean) =>
    onChange(
      on
        ? { ...value, points_per_game: 4, point_cap: undefined, games_to_win: undefined, games_per_set: 6, sets_to_win: 2 }
        : { ...value, points_per_game: 7, point_cap: undefined, games_to_win: 1, games_per_set: undefined, sets_to_win: undefined },
    )

  return (
    <div className="flex flex-col gap-3">
      <ToggleRow label="Games make up sets" checked={inSets} onChange={setSets} />
      <div className="grid grid-cols-2 gap-2">
        <NumberField
          label="Points per game"
          value={value.points_per_game}
          min={1}
          onChange={(v) => onChange(withPoints(value, v || (inSets ? 4 : 7)))}
        />
        {!tennisGame && (
          <NumberField
            label="Points cap"
            value={value.point_cap}
            min={value.points_per_game}
            placeholder="Win by 2"
            onChange={(v) => onChange({ ...value, point_cap: v ? Math.max(v, value.points_per_game) : undefined })}
          />
        )}
        {!inSets && (
          <NumberField
            label="Games to win"
            value={value.games_to_win}
            min={1}
            placeholder="No limit"
            onChange={(v) => onChange({ ...value, games_to_win: v || undefined })}
          />
        )}
      </div>
      {tennisGame && (
        <div className="flex flex-col gap-1.5">
          <span className="text-xs text-muted-foreground">At deuce (4 points reads 15, 30, 40)</span>
          <div role="radiogroup" aria-label="At deuce" className="flex flex-wrap gap-2">
            {deuce.map(({ label, cap }) => (
              <button
                key={label}
                type="button"
                role="radio"
                aria-checked={value.point_cap === cap}
                className={chip(value.point_cap === cap)}
                onClick={() => onChange({ ...value, point_cap: cap })}
              >
                {label}
              </button>
            ))}
          </div>
        </div>
      )}
      {inSets && (
        <>
          <div className="grid grid-cols-2 gap-2">
            <NumberField
              label="Sets to win"
              value={value.sets_to_win}
              min={1}
              placeholder="No limit"
              onChange={(v) => onChange({ ...value, sets_to_win: v || undefined })}
            />
            <NumberField
              label="Games per set"
              value={value.games_per_set}
              min={1}
              onChange={(v) => onChange({ ...value, games_per_set: v || 6 })}
            />
            <NumberField
              label="Tiebreak points"
              value={value.tiebreak_points}
              min={1}
              onChange={(v) => onChange({ ...value, tiebreak_points: v || 7 })}
            />
            {value.final_set_match_tiebreak && (
              <NumberField
                label="Match tiebreak points"
                value={value.match_tiebreak_points}
                min={1}
                onChange={(v) => onChange({ ...value, match_tiebreak_points: v || 10 })}
              />
            )}
          </div>
          <ToggleRow
            label="Match tiebreak for the deciding set"
            checked={value.final_set_match_tiebreak}
            onChange={(on) => onChange({ ...value, final_set_match_tiebreak: on })}
          />
        </>
      )}
    </div>
  )
}

/** `format` with a new points target. A tennis game's golden or star point,
 *  and a cap under the new target, make no sense afterwards. */
function withPoints(format: RacketFormat, points: number): RacketFormat {
  const cap = format.point_cap
  const keep = cap !== undefined && format.points_per_game !== 4 && points !== 4
  return { ...format, points_per_game: points, point_cap: keep ? Math.max(cap, points) : undefined }
}

/**
 * Sport-specific match format settings (half length, overs limit, penalty
 * runs, ...) — `null` while unset, in which case the app just falls back to
 * its own defaults everywhere (see `lib/matchFormat`) without the match
 * having pinned specific values. Renders nothing for a sport with no format
 * modelled yet (only football, cricket, and netball, matching the backend
 * union).
 *
 * The on/off toggle here is for *creating* a match, where "unset" is a real,
 * meaningful choice. There's no way to clear a format back to unset once
 * one exists (the update API only supports leaving it unchanged or setting
 * it, not clearing it) — editing an existing match's format uses
 * `FootballFields`/`CricketFields`/`NetballFields` directly instead, always
 * against a concrete value.
 */
export function MatchFormatEditor({
  sport,
  value,
  onChange,
}: {
  sport: MatchType
  value: MatchFormat | null
  onChange: (value: MatchFormat | null) => void
}) {
  if (sport !== 'football' && sport !== 'cricket' && sport !== 'netball') return null

  const enabled = value !== null

  return (
    <div>
      <ToggleRow
        label="Customize match format"
        checked={enabled}
        onChange={(on) => {
          if (!on) {
            onChange(null)
            return
          }
          onChange(
            sport === 'cricket'
              ? { sport: 'Cricket', ...DEFAULT_CRICKET_FORMAT }
              : sport === 'netball'
                ? { sport: 'Netball', ...DEFAULT_NETBALL_FORMAT }
                : { sport: 'Football', ...DEFAULT_FOOTBALL_FORMAT },
          )
        }}
      />
      {enabled && (
        <div className="mt-2 border-t pt-3">
          {value.sport === 'Cricket' ? (
            <CricketFields
              value={value}
              onChange={(v) => onChange({ sport: 'Cricket', ...v })}
            />
          ) : value.sport === 'Netball' ? (
            <NetballFields
              value={value}
              onChange={(v) => onChange({ sport: 'Netball', ...v })}
            />
          ) : value.sport === 'Football' ? (
            <FootballFields
              value={value}
              onChange={(v) => onChange({ sport: 'Football', ...v })}
            />
          ) : null}
        </div>
      )}
    </div>
  )
}
