import { useLayoutEffect, useMemo, useRef, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router-dom'
import { ChevronLeft, ChevronRight, Download, RotateCcw } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { DialogContent, DialogTitle } from '@/components/ui/dialog'
import { fetchClient } from '@/lib/api-client'
import { buildAnnual, yearRange, type Annual } from '@/lib/annual'
import type { components } from '@/types/api'
import { loadFonts } from './artwork'
import { animationDuration, chapters, drawCard } from './cards'

async function loadAnnual(userId: string, year: number, signal: AbortSignal) {
  const matches: components['schemas']['SearchMatch'][] = []
  const query = { participant: userId, ...yearRange(year), limit: 50 }
  let cursor: string | undefined
  do {
    const response = await fetchClient.GET('/matches', {
      params: { query: { ...query, cursor } },
      signal,
    })
    if (!response.data) throw new Error('Could not read match history')
    matches.push(...response.data.items)
    const nextCursor = response.data.next_cursor
    if (nextCursor && nextCursor === cursor) throw new Error('Match search returned a repeated cursor')
    cursor = nextCursor
  } while (cursor)

  const annual = buildAnnual(matches, userId, year)
  // Resolve just the most frequent teammate, once across all pages. A deleted
  // account shouldn't prevent the rest of the annual from being available.
  if (annual.duo) {
    const player = await fetchClient.GET('/users/{user_id}', {
      params: { path: { user_id: annual.duo.id } },
      signal,
    })
    return { annual, teammate: player.data?.name }
  }
  return { annual }
}

interface Props {
  userId: string
  name: string
  initialYear: number
}

export default function MatchdayAnnual({ userId, name, initialYear }: Props) {
  const [year, setYear] = useState(initialYear)
  const current = new Date().getFullYear()
  const result = useQuery({
    queryKey: ['matchday-annual', userId, year],
    staleTime: 5 * 60_000,
    refetchOnWindowFocus: false,
    queryFn: async ({ signal }) => {
      const [data] = await Promise.all([loadAnnual(userId, year, signal), loadFonts()])
      return data
    },
  })
  return (
    <DialogContent
      aria-describedby={undefined}
      className="max-h-dvh max-w-[460px] gap-2 overflow-y-auto border-0 bg-[#201e1a] px-3 py-3 text-[#f8edd4]"
    >
      <div className="flex items-center justify-between pr-10">
        <DialogTitle className="font-serif text-base italic sm:text-lg">Matchday Annual</DialogTitle>
        <div className="flex items-center text-sm font-bold">
          <button
            aria-label="Previous year"
            className="p-2"
            disabled={year <= 1900}
            onClick={() => setYear(year - 1)}
          >
            <ChevronLeft size={16} />
          </button>
          {year}
          <button
            aria-label="Next year"
            className="p-2 disabled:opacity-30"
            disabled={year >= current}
            onClick={() => setYear(year + 1)}
          >
            <ChevronRight size={16} />
          </button>
        </div>
      </div>
      {result.data?.annual.played ? (
        <Story key={year} {...result.data} name={name} />
      ) : (
        <div role="status" className="grid min-h-56 place-content-center gap-4 text-center">
          {result.isPending ? (
            'Putting your annual together…'
          ) : result.isError ? (
            <>
              Couldn’t load your matches.<Button onClick={() => result.refetch()}>Try again</Button>
            </>
          ) : (
            <>
              No confirmed matches in {year}.<br />
              Try another year above.
            </>
          )}
        </div>
      )}
    </DialogContent>
  )
}

function Story({ annual, teammate, name }: { annual: Annual; teammate?: string; name: string }) {
  const [index, setIndex] = useState(0)
  const canvas = useRef<HTMLCanvasElement>(null)
  const poster = useRef<HTMLCanvasElement | null>(null)
  const touch = useRef(0)
  const pages = useMemo(() => chapters(annual, teammate), [annual, teammate])
  const current = Math.min(index, pages.length - 1)
  const page = pages[current]
  const last = current === pages.length - 1
  const next = () => setIndex(last ? 0 : current + 1)
  const back = () => setIndex(Math.max(0, current - 1))
  useLayoutEffect(() => {
    const el = canvas.current!
    // Keep the finished card separate so Save and screen readers always get
    // the final numbers, even on the first frame of a count-up.
    const still = (poster.current ??= document.createElement('canvas'))
    still.width = 1080
    still.height = 1920
    el.setAttribute('aria-label', drawCard(still, annual, name, pages, current))

    const reduced = window.matchMedia('(prefers-reduced-motion: reduce)')
    let frame: number
    const finish = () => {
      cancelAnimationFrame(frame)
      el.width = still.width
      el.height = still.height
      el.getContext('2d')!.drawImage(still, 0, 0)
    }
    if (reduced.matches) {
      finish()
      return
    }

    // Render motion at a lower resolution and swap in the print at rest.
    el.width = 720
    el.height = 1280
    const start = performance.now()
    function animate(now: number) {
      const elapsed = now - start
      if (elapsed >= animationDuration) return finish()
      drawCard(el, annual, name, pages, current, elapsed)
      frame = requestAnimationFrame(animate)
    }
    animate(start)
    reduced.addEventListener('change', finish)
    return () => {
      cancelAnimationFrame(frame)
      reduced.removeEventListener('change', finish)
    }
  }, [current, annual, name, pages])
  function save() {
    const link = document.createElement('a')
    link.href = poster.current!.toDataURL('image/png')
    link.download = `Agon-${annual.year}-${current + 1}-${page.kind}.png`
    link.click()
  }
  return (
    <div
      className="grid gap-2"
      onKeyDown={(e) => {
        if (e.key === 'ArrowRight') next()
        if (e.key === 'ArrowLeft') back()
      }}
    >
      <div className="flex gap-1" aria-hidden>
        {pages.map((_, i) => (
          <span
            key={i}
            className={'h-1 flex-1 rounded-full ' + (i <= current ? 'bg-[#f8edd4]' : 'bg-white/20')}
          />
        ))}
      </div>
      <div
        className="relative mx-auto w-full touch-pan-y"
        style={{ maxWidth: 'calc((100dvh - 165px) * 0.5625)' }}
        onTouchStart={(e) => {
          touch.current = e.touches[0].clientX
        }}
        onTouchEnd={(e) => {
          const delta = e.changedTouches[0].clientX - touch.current
          if (Math.abs(delta) > 40) {
            e.preventDefault()
            if (delta > 0) back()
            else next()
          }
        }}
      >
        <canvas role="img" ref={canvas} className="w-full rounded" width={1080} height={1920} />
        <button
          className="absolute inset-y-0 left-0 w-1/3"
          tabIndex={-1}
          aria-label="Previous card"
          onClick={back}
        />
        <button
          className="absolute inset-y-0 right-0 w-2/3"
          tabIndex={-1}
          aria-label="Next card"
          onClick={next}
        />
      </div>
      <div className="flex items-center justify-between">
        <Button variant="ghost" disabled={!current} onClick={back}>
          <ChevronLeft />
          Back
        </Button>
        <span aria-live="polite" className="text-sm">
          {current + 1} / {pages.length}
        </span>
        <Button variant="ghost" onClick={next}>
          {last ? (
            <>
              Replay
              <RotateCcw />
            </>
          ) : (
            <>
              Next
              <ChevronRight />
            </>
          )}
        </Button>
      </div>
      <div className="flex items-center justify-center gap-6 text-sm">
        {'game' in page && (
          <Link className="underline" to={'/matches/' + page.game.id}>
            View match
          </Link>
        )}
        <Button className="bg-[#f8edd4] text-[#201e1a] hover:bg-white" onClick={save}>
          <Download />
          Save PNG
        </Button>
      </div>
    </div>
  )
}
