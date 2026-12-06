import { useId, useMemo } from 'react'
import { Heart, Info, MapPin, Route } from 'lucide-react'
import { Skeleton } from '@/components/ui/skeleton'
import { layOutOnPitch } from '@/lib/heatMap'
import {
  usePlayerMetricSeries,
  type PlayerMetricsSummary,
} from '@/hooks/useMatchMetrics'

const HEART = '#D9542B'
const BUCKET_MIN = 5
/** A gap this long between heart rate readings breaks the line (half-time,
 *  or the watch off), instead of drawing a straight line across it. */
const GAP_MIN = 3
/** Most points the heat map draws; more adds blur work and no detail. */
const MAX_HEAT_POINTS = 700

const W = 326

/** What a player's watch recorded, shown inside their expanded Players tab
 *  row: the summary tiles, heart rate and distance graphs, and the heat map
 *  when their GPS was good enough. */
export function PlayerMetricsPanel({ matchId, summary }: { matchId: string; summary: PlayerMetricsSummary }) {
  const userId = summary.user_id
  const hasHeart = summary.max_heart_rate_bpm != null
  const hasDistance = summary.distance_m != null
  return (
    <div className="flex flex-col gap-3.5 px-4 pb-[18px] pt-1">
      <div className="flex gap-2">
        {hasHeart && <Tile icon={<Heart className="size-3" fill={HEART} stroke={HEART} />} label="MAX HR" value={summary.max_heart_rate_bpm} unit="bpm" color={HEART} />}
        {hasHeart && <Tile icon={<Heart className="size-3" stroke="#E9A38C" fill="#E9A38C" />} label="AVG HR" value={summary.avg_heart_rate_bpm} unit="bpm" color={HEART} />}
        {hasDistance && <Tile icon={<Route className="size-3 text-primary" />} label="DISTANCE" value={((summary.distance_m ?? 0) / 1000).toFixed(1)} unit="km" color="var(--primary)" />}
      </div>
      {hasHeart && <HeartRateGraph matchId={matchId} userId={userId} avg={summary.avg_heart_rate_bpm} />}
      {hasDistance && <DistanceGraph matchId={matchId} userId={userId} />}
      <HeatMap matchId={matchId} userId={userId} available={summary.gps_heat_map_available} />
    </div>
  )
}

function Tile({ icon, label, value, unit, color }: { icon: React.ReactNode; label: string; value?: number | string | null; unit: string; color: string }) {
  return (
    <div className="flex min-w-0 flex-1 flex-col gap-1 rounded-[14px] bg-muted/60 p-3">
      <span className="flex items-center gap-1 text-[11px] font-bold tracking-[0.4px] text-muted-foreground">
        {icon}
        {label}
      </span>
      <span className="font-display text-[26px] font-extrabold leading-[1.05]" style={{ color }}>
        {value ?? '–'}
        <span className="ml-0.5 font-sans text-xs font-semibold text-muted-foreground">{unit}</span>
      </span>
    </div>
  )
}

function SubHead({ icon, title, note }: { icon: React.ReactNode; title: string; note?: string }) {
  return (
    <div className="mt-1 flex items-center gap-1.5 text-[13px] font-bold">
      {icon}
      <span className="flex-1">{title}</span>
      {note && <span className="text-xs font-medium text-muted-foreground">{note}</span>}
    </div>
  )
}

function GraphSkeleton({ height }: { height: number }) {
  return <Skeleton className="w-full rounded-[14px]" style={{ height }} />
}

function HeartRateGraph({ matchId, userId, avg }: { matchId: string; userId: string; avg?: number | null }) {
  const series = usePlayerMetricSeries(matchId, userId, 'heart_rate', true)
  const points = series.data?.points
  const chart = useMemo(() => {
    if (!points || points.length < 2) return null
    const t0 = new Date(points[0].at).getTime()
    const pts = points.map((p) => ({ m: (new Date(p.at).getTime() - t0) / 60_000, bpm: p.bpm }))
    const totalMin = Math.max(pts[pts.length - 1].m, 1)
    const lo = Math.min(...pts.map((p) => p.bpm))
    const hi = Math.max(...pts.map((p) => p.bpm))
    const yMin = Math.floor((lo - 10) / 20) * 20
    const yMax = Math.ceil((hi + 10) / 20) * 20
    const segments: { m: number; bpm: number }[][] = []
    for (const p of pts) {
      const seg = segments[segments.length - 1]
      if (seg && p.m - seg[seg.length - 1].m <= GAP_MIN) seg.push(p)
      else segments.push([p])
    }
    return { totalMin, yMin, yMax, segments, peak: pts.reduce((a, b) => (b.bpm > a.bpm ? b : a)) }
  }, [points])

  const H = 170
  const gx0 = 30
  const gx1 = W - 4
  const gy0 = 10
  const gy1 = H - 26
  return (
    <div className="flex flex-col gap-2.5">
      <SubHead icon={<Heart className="size-3.5" fill={HEART} stroke={HEART} />} title="Heart rate" note="bpm" />
      {series.isPending ? (
        <GraphSkeleton height={H} />
      ) : !chart ? (
        <p className="text-[13px] text-muted-foreground">Not enough readings to draw a graph.</p>
      ) : (
        <>
          <svg viewBox={`0 0 ${W} ${H}`} className="block h-auto w-full" role="img" aria-label={`Heart rate over the match, peaking at ${chart.peak.bpm} beats per minute`}>
            {(() => {
              const X = (m: number) => gx0 + ((gx1 - gx0) * m) / chart.totalMin
              const Y = (v: number) => gy1 - ((gy1 - gy0) * (v - chart.yMin)) / (chart.yMax - chart.yMin)
              const ticks = [chart.yMin + (chart.yMax - chart.yMin) * 0.25, chart.yMin + (chart.yMax - chart.yMin) * 0.5, chart.yMin + (chart.yMax - chart.yMin) * 0.75].map(Math.round)
              const xTicks = Array.from({ length: Math.floor(chart.totalMin / 15) + 1 }, (_, i) => i * 15)
              return (
                <>
                  {ticks.map((v) => (
                    <g key={v}>
                      <line x1={gx0} x2={gx1} y1={Y(v)} y2={Y(v)} className="stroke-border" strokeWidth={1} />
                      <text x={gx0 - 6} y={Y(v) + 3} textAnchor="end" fontSize={10} className="fill-muted-foreground">{v}</text>
                    </g>
                  ))}
                  {avg != null && <line x1={gx0} x2={gx1} y1={Y(avg)} y2={Y(avg)} stroke={HEART} strokeWidth={1} strokeDasharray="3 3" opacity={0.7} />}
                  {chart.segments.map((seg, i) => {
                    if (seg.length < 2) return null
                    const d = 'M' + seg.map((p) => `${X(p.m).toFixed(1)},${Y(p.bpm).toFixed(1)}`).join(' L')
                    const area = `${d} L${X(seg[seg.length - 1].m).toFixed(1)},${gy1} L${X(seg[0].m).toFixed(1)},${gy1} Z`
                    return (
                      <g key={i}>
                        <path d={area} fill={HEART} opacity={0.1} />
                        <path d={d} fill="none" stroke={HEART} strokeWidth={2} strokeLinejoin="round" strokeLinecap="round" />
                      </g>
                    )
                  })}
                  <circle cx={X(chart.peak.m)} cy={Y(chart.peak.bpm)} r={4.5} className="fill-card" stroke={HEART} strokeWidth={2.5} />
                  <text x={Math.min(Math.max(X(chart.peak.m), gx0 + 30), gx1 - 30)} y={Y(chart.peak.bpm) - 9} textAnchor="middle" fontSize={11} fontWeight={700} fill={HEART}>
                    {chart.peak.bpm}
                  </text>
                  {xTicks.map((m) => (
                    <text key={m} x={X(m)} y={H - 8} textAnchor="middle" fontSize={10} className="fill-muted-foreground">{m}′</text>
                  ))}
                </>
              )
            })()}
          </svg>
          <div className="flex gap-3.5 text-xs text-muted-foreground">
            <span className="flex items-center gap-1.5"><span className="w-3.5 border-t-2" style={{ borderColor: HEART }} />Heart rate</span>
            {avg != null && <span className="flex items-center gap-1.5"><span className="w-3.5 border-t border-dashed" style={{ borderColor: HEART }} />Average {avg}</span>}
          </div>
        </>
      )}
    </div>
  )
}

function DistanceGraph({ matchId, userId }: { matchId: string; userId: string }) {
  const series = usePlayerMetricSeries(matchId, userId, 'distance', true)
  const points = series.data?.points
  const buckets = useMemo(() => {
    if (!points || points.length === 0) return null
    const t0 = new Date(points[0].at).getTime()
    const sums: number[] = []
    for (const p of points) {
      const i = Math.floor((new Date(p.at).getTime() - t0) / 60_000 / BUCKET_MIN)
      sums[i] = (sums[i] ?? 0) + p.metres
    }
    return Array.from(sums, (v) => v ?? 0)
  }, [points])

  const H = 120
  const gx0 = 30
  const gx1 = W - 4
  const gy0 = 8
  const gy1 = H - 24
  return (
    <div className="flex flex-col gap-2.5">
      <SubHead icon={<Route className="size-3.5 text-primary" />} title="Distance" note={`metres per ${BUCKET_MIN} minutes`} />
      {series.isPending ? (
        <GraphSkeleton height={H} />
      ) : !buckets ? (
        <p className="text-[13px] text-muted-foreground">No distance recorded.</p>
      ) : (
        (() => {
          const max = Math.max(...buckets, 1)
          const top = Math.ceil(max / 100) * 100
          const slot = (gx1 - gx0) / buckets.length
          const Y = (v: number) => gy1 - ((gy1 - gy0) * v) / top
          return (
            <svg viewBox={`0 0 ${W} ${H}`} className="block h-auto w-full" role="img" aria-label={`Distance covered in each ${BUCKET_MIN} minutes`}>
              {[0, top / 2, top].map((v) => (
                <g key={v}>
                  <line x1={gx0} x2={gx1} y1={Y(v)} y2={Y(v)} className="stroke-border" strokeWidth={1} />
                  <text x={gx0 - 6} y={Y(v) + 3} textAnchor="end" fontSize={10} className="fill-muted-foreground">{Math.round(v)}</text>
                </g>
              ))}
              {buckets.map((v, i) => (
                <rect key={i} x={gx0 + slot * i + 3} y={Y(v)} width={Math.max(slot - 6, 1)} height={gy1 - Y(v)} rx={4} className="fill-primary" />
              ))}
              {buckets.map((_, i) =>
                i % Math.max(1, Math.ceil(buckets.length / 5)) === 0 ? (
                  <text key={i} x={gx0 + slot * i + slot / 2} y={H - 8} textAnchor="middle" fontSize={10} className="fill-muted-foreground">
                    {i * BUCKET_MIN}′
                  </text>
                ) : null,
              )}
            </svg>
          )
        })()
      )}
    </div>
  )
}

function HeatMap({ matchId, userId, available }: { matchId: string; userId: string; available: boolean }) {
  const filterId = useId()
  const series = usePlayerMetricSeries(matchId, userId, 'gps', available)
  const layout = useMemo(() => {
    const pts = series.data?.points
    if (!pts) return null
    return layOutOnPitch(pts)
  }, [series.data])

  const H = Math.round((W * 68) / 105)
  const m = 8
  const bw = (W - 2 * m) * 0.16
  const bh = (H - 2 * m) * 0.58
  const line = { stroke: '#fff', strokeWidth: 1.6, fill: 'none', opacity: 0.9 } as const
  const step = layout ? Math.max(1, Math.ceil(layout.points.length / MAX_HEAT_POINTS)) : 1
  const drawn = layout ? layout.points.filter((_, i) => i % step === 0) : []

  return (
    <div className="flex flex-col gap-2.5">
      <SubHead icon={<MapPin className="size-3.5 text-[#C2410C]" />} title="Heat map" note={available ? 'where they spent the match' : undefined} />
      {available && series.isPending ? (
        <GraphSkeleton height={H} />
      ) : (
        <div className="relative overflow-hidden rounded-[14px]">
          <svg viewBox={`0 0 ${W} ${H}`} className="block h-auto w-full" role="img" aria-label={layout ? 'Heat map of where the player spent the match' : 'Pitch'}>
            <defs>
              <filter id={filterId} x="-20%" y="-20%" width="140%" height="140%">
                <feGaussianBlur stdDeviation={W / 45} />
              </filter>
            </defs>
            <rect width={W} height={H} fill={layout ? '#CFE3D4' : '#E7E4DB'} />
            {layout &&
              [0, 2, 4, 6, 8].map((i) => <rect key={i} x={(W * i) / 10} y={0} width={W / 10} height={H} fill="#fff" opacity={0.14} />)}
            <rect x={m} y={m} width={W - 2 * m} height={H - 2 * m} {...line} />
            <line x1={W / 2} y1={m} x2={W / 2} y2={H - m} {...line} />
            <circle cx={W / 2} cy={H / 2} r={H * 0.14} {...line} />
            <rect x={m} y={(H - bh) / 2} width={bw} height={bh} {...line} />
            <rect x={W - m - bw} y={(H - bh) / 2} width={bw} height={bh} {...line} />
            {layout && (
              <g filter={`url(#${filterId})`}>
                {drawn.map((p, i) => (
                  <circle key={i} cx={m + (W - 2 * m) * p.x} cy={m + (H - 2 * m) * p.y} r={W / 26} fill="#F26B21" opacity={0.13} />
                ))}
                {drawn.filter((_, i) => i % 3 === 0).map((p, i) => (
                  <circle key={`c${i}`} cx={m + (W - 2 * m) * p.x} cy={m + (H - 2 * m) * p.y} r={W / 50} fill="#E11D2E" opacity={0.14} />
                ))}
              </g>
            )}
          </svg>
          {!available && (
            <div className="absolute inset-0 flex items-center justify-center p-[22px]">
              <div className="flex items-start gap-2.5 rounded-[14px] border border-dashed border-muted-foreground/60 bg-card/95 px-3.5 py-3">
                <Info className="mt-0.5 size-[18px] shrink-0 text-muted-foreground" />
                <span className="text-[13px] leading-[1.4] text-ink-soft">
                  Not shown: the watch&apos;s GPS wasn&apos;t accurate enough in this match for a reliable heat map. Heart rate and distance are still counted.
                </span>
              </div>
            </div>
          )}
        </div>
      )}
      {layout && (
        <div className="flex items-center justify-end gap-1.5 text-xs text-muted-foreground">
          Less
          <span className="h-2 w-[70px] rounded bg-gradient-to-r from-[#F26B21]/15 via-[#F26B21] to-[#E11D2E]" />
          More
        </div>
      )}
    </div>
  )
}

