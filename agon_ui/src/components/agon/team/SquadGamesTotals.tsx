import type { components } from '@/types/api'

type TeamSummary = components['schemas']['TeamSummary']

/** Games · Goals · Goals per game, for in-house games (no W/D/L). */
export function SquadGamesTotals({
  summary,
  label = 'SQUAD GAMES',
}: {
  summary: TeamSummary
  label?: string
}) {
  const games = summary.squad.games
  const goals = summary.squad.stats.football?.goals ?? summary.squad.stats.netball?.goals
  const stats = [
    { v: `${games}`, l: 'Games' },
    ...(goals !== undefined
      ? [
          { v: `${goals}`, l: 'Goals' },
          { v: games === 0 ? '–' : (goals / games).toFixed(1), l: 'Goals / game' },
        ]
      : []),
  ]
  return (
    <section
      aria-label="Squad games"
      className="flex flex-col gap-3.5 rounded-[20px] border border-banner-tint-border bg-banner-tint p-[18px]"
    >
      {label && (
        <span className="text-[11px] font-bold tracking-wider text-banner-tint-muted-foreground">
          {label}
        </span>
      )}
      <div className="grid grid-cols-3 gap-2">
        {stats.map((s) => (
          <div key={s.l}>
            <div className="font-display text-[30px] leading-none font-extrabold">{s.v}</div>
            <div className="text-xs text-banner-tint-muted-foreground">{s.l}</div>
          </div>
        ))}
      </div>
    </section>
  )
}
