import { useEffect } from 'react'
import { RefreshCw } from 'lucide-react'
import { useRegisterSW } from 'virtual:pwa-register/react'

const CHECK_INTERVAL_MS = 30 * 60 * 1000
/** An update found this soon after opening is applied without asking: nothing
 *  has been typed or scored yet, so there is nothing to lose. */
const AUTO_APPLY_WINDOW_MS = 5000
const openedAt = Date.now()

/** Registers the service worker, keeps checking for a newer deploy, and shows
 *  a strip with an Update button once one has been downloaded. A browser only
 *  looks for a new service worker on navigation, which an installed PWA or a
 *  long-lived tab rarely does, so this also checks on an interval and whenever
 *  the app comes back to the foreground, as well as once at startup. An update found within the first few seconds is applied automatically. The reload is the user's choice so an
 *  in-progress form or live score is never thrown away. */
export function UpdateBanner() {
  const {
    needRefresh: [needRefresh],
    updateServiceWorker,
  } = useRegisterSW({
    onNeedRefresh() {
      if (Date.now() - openedAt < AUTO_APPLY_WINDOW_MS) void updateServiceWorker(true)
    },
    onRegisteredSW(_url, registration) {
      if (!registration) return
      const check = () => {
        if (navigator.onLine && !registration.installing) {
          void registration.update().catch(() => {})
        }
      }
      check()
      setInterval(check, CHECK_INTERVAL_MS)
      document.addEventListener('visibilitychange', () => {
        if (document.visibilityState === 'visible') check()
      })
    },
  })

  useEffect(() => {
    // A hard reload during a deploy can leave an old tab pointing at chunks
    // that no longer exist; reloading onto the new build fixes it.
    const onChunkError = () => void updateServiceWorker(true)
    window.addEventListener('vite:preloadError', onChunkError)
    return () => window.removeEventListener('vite:preloadError', onChunkError)
  }, [updateServiceWorker])

  if (!needRefresh) return null

  return (
    <div
      role="status"
      className="sticky top-0 z-20 flex items-center justify-center gap-3 bg-primary px-4 py-1.5 text-xs font-medium text-primary-foreground"
    >
      <span>A new version of Agon is available</span>
      <button
        type="button"
        onClick={() => void updateServiceWorker(true)}
        className="inline-flex items-center gap-1 rounded-full bg-primary-foreground px-2.5 py-0.5 font-semibold text-primary"
      >
        <RefreshCw className="size-3" />
        Update
      </button>
    </div>
  )
}
