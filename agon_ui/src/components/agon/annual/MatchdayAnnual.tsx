import { useLayoutEffect, useMemo, useRef, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router-dom'
import { ChevronLeft, ChevronRight, ExternalLink, Share2 } from 'lucide-react'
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
      className="left-0 top-0 h-dvh max-h-dvh w-screen max-w-none translate-x-0 translate-y-0 gap-0 overflow-hidden rounded-none border-0 bg-[#201e1a] p-0 text-[#f8edd4] sm:rounded-none [&>button:last-child]:top-8 [&>button:last-child]:z-30 [&>button:last-child]:text-[#f8edd4]"
    >
      <DialogTitle className="sr-only">Matchday Annual {year}</DialogTitle>
      {result.data?.annual.played ? (
        <Story key={year} {...result.data} name={name} />
      ) : (
        <div role="status" className="grid h-full place-content-center justify-items-center gap-4 p-6 text-center">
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
          {result.isPending ? (
            'Putting your annual together…'
          ) : result.isError ? (
            <>
              Couldn’t load your matches.<Button onClick={() => result.refetch()}>Try again</Button>
            </>
          ) : (
            <>No confirmed matches in {year}. Try another year above.</>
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
  const next = () => setIndex(last ? current : current + 1)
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
  const shareUrl = `${window.location.origin}/profile?annual=${annual.year}`
  const [copied, setCopied] = useState(false)
  async function copyLink() {
    await navigator.clipboard.writeText(shareUrl)
    setCopied(true)
    setTimeout(() => setCopied(false), 2000)
  }
  async function share() {
    const blob = await new Promise<Blob | null>((resolve) => poster.current!.toBlob(resolve, 'image/png'))
    if (!blob) return
    const file = new File([blob], `Agon-${annual.year}-${current + 1}-${page.kind}.png`, { type: 'image/png' })
    const text = `My ${annual.year} on Agon. See yours:`
    if (navigator.canShare?.({ files: [file] })) {
      try {
        await navigator.share({ files: [file], title: `My ${annual.year} on Agon`, text, url: shareUrl })
      } catch {
        // The share sheet was dismissed.
      }
      return
    }
    // No file sharing here (most desktop browsers): save the image instead.
    const link = document.createElement('a')
    link.href = URL.createObjectURL(blob)
    link.download = file.name
    link.click()
    URL.revokeObjectURL(link.href)
  }
  return (
    <div
      className={'absolute inset-0 flex touch-pan-y justify-center ' + (last ? 'items-start pt-12' : 'items-center')}
      onKeyDown={(e) => {
        if (e.key === 'ArrowRight') next()
        if (e.key === 'ArrowLeft') back()
      }}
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
      <div
        className={'relative aspect-[9/16] overflow-hidden transition-[width] ' + (last ? 'rounded-3xl' : '')}
        style={{
          // The last card shrinks into a rounded box to make room for the share panel.
          width: last ? 'min(78vw, (100dvh - 300px) * 0.5625)' : 'min(100vw, 100dvh * 0.5625)',
        }}
      >
        <canvas role="img" ref={canvas} className="block h-full w-full" width={1080} height={1920} />
        <button className="absolute inset-y-0 left-0 w-1/3" tabIndex={-1} aria-label="Previous card" onClick={back} />
        <button className="absolute inset-y-0 right-0 w-2/3" tabIndex={-1} aria-label="Next card" onClick={next} />
      </div>
      <div
        className="pointer-events-none absolute inset-x-0 top-0 mx-auto flex w-[min(100vw,calc(100dvh*0.5625))] gap-1 px-3 pt-[max(0.75rem,env(safe-area-inset-top))]"
        aria-hidden
      >
        {pages.map((_, i) => (
          <span
            key={i}
            className={'h-1 flex-1 rounded-full ' + (i <= current ? 'bg-[#f8edd4]' : 'bg-white/30')}
          />
        ))}
      </div>
        {'game' in page && (
          <Button asChild className="absolute bottom-[max(1.5rem,env(safe-area-inset-bottom))] left-1/2 z-10 -translate-x-1/2 bg-[#f8edd4] text-[#201e1a] hover:bg-white">
            <Link to={'/matches/' + page.game.id}>
              <ExternalLink />
              View match
            </Link>
          </Button>
        )}
        {last && (
          <div className="absolute inset-x-0 bottom-0 z-10 mx-auto max-w-md rounded-t-[28px] bg-[#f8edd4] px-6 pb-[max(1.5rem,env(safe-area-inset-bottom))] pt-5 text-[#201e1a]">
            <div className="font-serif text-2xl font-bold italic">Share your year</div>
            <p className="mb-3 mt-1 text-sm opacity-70">Your card goes out as an image. The link lets friends see their own year.</p>
            <div className="flex items-center justify-between gap-2 rounded-lg bg-[#201e1a]/10 py-2 pl-3 pr-1 text-sm">
              <span className="truncate">Link to their own annual</span>
              <Button variant="ghost" size="sm" className="font-bold" onClick={copyLink}>
                {copied ? 'Copied' : 'Copy link'}
              </Button>
            </div>
            <Button className="mt-3 h-14 w-full bg-[#201e1a] text-base font-bold text-[#f8edd4] hover:bg-black" onClick={share}>
              <Share2 />
              Share my year
            </Button>
          </div>
        )}
      <span aria-live="polite" className="sr-only">
        {current + 1} / {pages.length}
      </span>
    </div>
  )
}
