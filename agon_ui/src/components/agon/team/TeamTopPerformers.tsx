import { Trophy } from 'lucide-react'
import type { components } from '@/types/api'
import { Avatar } from '@/components/agon/Avatar'
import { headlineStat } from '@/lib/teamStats'

type TeamLeaderboard = components['schemas']['TeamLeaderboard']
type TeamLeaderboardRow = components['schemas']['TeamLeaderboardRow']

interface Award {
  label: string
  row: TeamLeaderboardRow
  value: number
}

/**
 * Up to three award tiles from the team's leaderboard in one sport: its top
 * scorer (goals, or runs for cricket), most assists (football) and most
 * appearances. Each is left out when nobody has any yet; the section is
 * left out when none remain.
 */
export function TeamTopPerformers({ leaderboard }: { leaderboard: TeamLeaderboard }) {
  const { rows, sport } = leaderboard
  const best = (score: (r: TeamLeaderboardRow) => number): [TeamLeaderboardRow, number] | null => {
    let top: [TeamLeaderboardRow, number] | null = null
    for (const r of rows) {
      const v = score(r)
      if (v > 0 && (!top || v > top[1])) top = [r, v]
    }
    return top
  }

  const awards: Award[] = []
  const scorer = best((r) => headlineStat(sport, r.stats)?.value ?? 0)
  if (scorer) {
    const label = sport === 'cricket' ? 'Top run-scorer' : 'Top scorer'
    awards.push({ label, row: scorer[0], value: scorer[1] })
  }
  const assists = best((r) => r.stats.football?.assists ?? 0)
  if (assists) awards.push({ label: 'Most assists', row: assists[0], value: assists[1] })
  const apps = best((r) => r.played)
  if (apps) awards.push({ label: 'Most appearances', row: apps[0], value: apps[1] })

  if (awards.length === 0) return null

  return (
    <section
      aria-label="Top performers"
      className="flex flex-col gap-3 rounded-[20px] bg-foreground p-4 text-background"
    >
      <div className="flex items-center gap-2">
        <Trophy className="size-4 text-warning" />
        <h2 className="font-display text-base font-bold">Top performers</h2>
      </div>
      <div className="grid grid-cols-3 gap-2">
        {awards.map((a) => (
          <div
            key={a.label}
            className="flex flex-col items-center gap-1.5 rounded-[14px] bg-background/10 px-1.5 py-3 text-center"
          >
            <Avatar
              name={a.row.name || 'Player'}
              imageUrl={a.row.profile_image?.image_url}
              size="lg"
              className="size-10 ring-2 ring-warning ring-offset-2 ring-offset-foreground"
              imagePx={40}
            />
            <div className="w-full truncate text-[13px] font-semibold">
              {(a.row.name || 'Player').split(' ')[0]}
            </div>
            <div className="font-display text-2xl leading-none font-extrabold">{a.value}</div>
            <div className="text-[11px] text-background/70">{a.label}</div>
          </div>
        ))}
      </div>
    </section>
  )
}
