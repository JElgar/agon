import { useEffect, useRef, useState } from 'react'
import { useIsFetching, useQueryClient } from '@tanstack/react-query'
import { ArrowDown, Loader2 } from 'lucide-react'
import { cn } from '@/lib/utils'

/** Pull distance (px, after resistance) that arms a refresh. */
const THRESHOLD = 72
/** Furthest the indicator can be dragged. */
const MAX_PULL = 120
/** Fraction of finger travel applied to the indicator. */
const RESISTANCE = 0.5
/** Shortest the spinner stays up, so a fast refetch doesn't just flash. */
const MIN_REFRESH_MS = 600

/**
 * Touch pull-down-to-refresh for the whole page: pulling down from the top of
 * the scroll position and releasing past the threshold refetches every query
 * the current screen has mounted. Does nothing on pointer devices, while a
 * dialog is open, or when the touch starts inside a scrolled inner container.
 */
export function PullToRefresh({ disabled = false }: { disabled?: boolean }) {
  const queryClient = useQueryClient()
  const [pull, setPull] = useState(0)
  const [refreshing, setRefreshing] = useState(false)
  const refreshingRef = useRef(false)
  const fetching = useIsFetching() > 0

  useEffect(() => {
    if (disabled) return
    let startX = 0
    let startY = 0
    let tracking = false
    let pulling = false
    let distance = 0

    const insideScrolledContainer = (el: EventTarget | null) => {
      let node = el instanceof HTMLElement ? el : null
      while (node && node !== document.body) {
        if (node.scrollTop > 0) return true
        node = node.parentElement
      }
      return false
    }

    const reset = () => {
      tracking = false
      pulling = false
      distance = 0
      setPull(0)
    }

    const onStart = (e: TouchEvent) => {
      if (refreshingRef.current || e.touches.length !== 1) return
      if (window.scrollY > 0) return
      const target = e.target as HTMLElement | null
      if (target?.closest('[role="dialog"], [data-no-pull-refresh]')) return
      if (insideScrolledContainer(target)) return
      startX = e.touches[0].clientX
      startY = e.touches[0].clientY
      tracking = true
    }

    const onMove = (e: TouchEvent) => {
      if (!tracking) return
      const dx = e.touches[0].clientX - startX
      const dy = e.touches[0].clientY - startY
      if (!pulling) {
        if (dy < 0 || Math.abs(dx) > Math.abs(dy)) {
          if (dy < -4 || Math.abs(dx) > 8) tracking = false
          return
        }
        if (dy < 8) return
        pulling = true
      }
      if (e.cancelable) e.preventDefault()
      distance = Math.min(MAX_PULL, dy * RESISTANCE)
      setPull(distance)
    }

    const onEnd = async () => {
      if (!tracking) return
      const armed = pulling && distance >= THRESHOLD
      reset()
      if (!armed) return
      refreshingRef.current = true
      setRefreshing(true)
      const minimum = new Promise((r) => setTimeout(r, MIN_REFRESH_MS))
      try {
        await Promise.all([
          queryClient.refetchQueries({ type: 'active' }),
          minimum,
        ])
      } catch {
        // A failed refetch leaves each query in its own error state.
      } finally {
        refreshingRef.current = false
        setRefreshing(false)
      }
    }

    document.addEventListener('touchstart', onStart, { passive: true })
    document.addEventListener('touchmove', onMove, { passive: false })
    document.addEventListener('touchend', onEnd)
    document.addEventListener('touchcancel', reset)
    return () => {
      document.removeEventListener('touchstart', onStart)
      document.removeEventListener('touchmove', onMove)
      document.removeEventListener('touchend', onEnd)
      document.removeEventListener('touchcancel', reset)
    }
  }, [disabled, queryClient])

  const visible = refreshing || pull > 0
  const offset = refreshing ? THRESHOLD * 0.6 : pull
  const armed = pull >= THRESHOLD

  return (
    <div
      aria-hidden={!visible}
      className="pointer-events-none fixed inset-x-0 top-0 z-50 flex justify-center xl:pl-[248px]"
      style={{
        transform: `translateY(${visible ? offset - 40 : -48}px)`,
        transition: pull > 0 ? 'none' : 'transform 200ms ease-out',
        opacity: visible ? 1 : 0,
      }}
    >
      <div
        role="status"
        aria-label={refreshing || fetching ? 'Refreshing' : 'Pull to refresh'}
        className="mt-[env(safe-area-inset-top)] flex size-10 items-center justify-center rounded-full border bg-card text-primary shadow-md"
      >
        {refreshing ? (
          <Loader2 className="size-5 animate-spin" />
        ) : (
          <ArrowDown
            className={cn('size-5 transition-transform', armed && 'rotate-180')}
          />
        )}
      </div>
    </div>
  )
}
