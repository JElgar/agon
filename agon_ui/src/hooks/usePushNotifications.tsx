import { createContext, useCallback, useContext, useEffect, useRef, useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import {
  deleteToken,
  getToken,
  isSupported,
  onMessage,
  type Messaging,
} from 'firebase/messaging'
import { ENABLED_KEY, TOKEN_KEY, attachPush, generation } from '@/lib/pushRegistration'
import { fetchClient } from '@/lib/api-client'
import {
  isFirebaseConfigured,
  vapidKey,
} from '@/lib/firebase'

/**
 * Whether this device has (or is getting) a registered FCM token.
 *  - `unsupported`: no Firebase config shipped (e.g. the VAPID key hasn't
 *    been generated yet), or the browser can't do FCM (missing SW/Notification
 *    APIs, or firebase's own `isSupported()` check — Safari private mode etc).
 *  - `off`: supported, but not registered on this device.
 *  - `enabling` / `disabling`: a permission prompt or (un)registration is in flight.
 *  - `on`: registered — this device receives push notifications.
 *  - `error`: the last enable/disable attempt failed (see `error`).
 */
export type PushStatus = 'unsupported' | 'off' | 'enabling' | 'disabling' | 'on' | 'error'

interface PushNotificationsContextType {
  status: PushStatus
  error: string | null
  enable: () => void
  disable: () => void
}

const PushNotificationsContext = createContext<PushNotificationsContextType | undefined>(
  undefined,
)

async function unregisterDevice(token: string): Promise<void> {
  const { error, response } = await fetchClient.POST('/devices/unregister', {
    body: { push_token: token },
  })
  // 404 means it's already gone server-side — the end state we want either way.
  if (error && response.status !== 404) {
    throw new Error('Failed to unregister this device')
  }
}

/**
 * Owns the FCM registration lifecycle for this browser: silently re-registers
 * on load if this device was previously enabled, exposes `enable`/`disable`
 * for an explicit opt-in/out UI (see NotificationsPage), and refreshes the
 * notification queries when a push arrives while the app is in the
 * foreground (background pushes are handled entirely by the service worker —
 * see public/firebase-messaging-sw.js).
 *
 * Mount once (in AuthenticatedApp, alongside AuthProvider) — consumers read
 * state via `usePushNotifications()`.
 */
export function PushNotificationsProvider({ children, account }: { children: React.ReactNode; account: string }) {
  const queryClient = useQueryClient()
  const [status, setStatus] = useState<PushStatus>('off')
  const [error, setError] = useState<string | null>(null)
  const messagingRef = useRef<Messaging | null>(null)

  useEffect(() => {
    let cancelled = false
    const attempt = generation

    async function init() {
      if (!isFirebaseConfigured()) return setStatus('unsupported')
      if (!('serviceWorker' in navigator) || !('Notification' in window)) {
        return setStatus('unsupported')
      }
      if (!(await isSupported())) return setStatus('unsupported')
      if (cancelled) return

      if (localStorage.getItem(ENABLED_KEY) !== account || Notification.permission !== 'granted') {
        return setStatus('off')
      }

      try {
        const messaging = await attachPush(account, attempt)
        if (!messaging) return
        if (cancelled) return
        messagingRef.current = messaging
        setStatus('on')
      } catch {
        // Config/browser looked fine but registration failed (offline, FCM
        // hiccup, revoked permission out of sync with our flag, ...). Fall
        // back to 'off' rather than 'error' — this is a silent background
        // retry, not a user-initiated action, so there's nothing to surface.
        if (!cancelled) setStatus('off')
      }
    }

    init()
    return () => {
      cancelled = true
    }
  }, [account])

  // Foreground messages: the backend already wrote the NotificationRecord the
  // push is about, so just refresh the same queries the in-app read paths
  // invalidate after any notification change (see NotificationsPage).
  useEffect(() => {
    const messaging = messagingRef.current
    if (status !== 'on' || !messaging) return
    return onMessage(messaging, () => {
      queryClient.invalidateQueries({ queryKey: ['notifications'] })
      queryClient.invalidateQueries({ queryKey: ['notifications-unread-count'] })
    })
  }, [status, queryClient])

  const enable = useCallback(() => {
    const attempt = generation
    setStatus('enabling')
    setError(null)
    void (async () => {
      try {
        const permission = await Notification.requestPermission()
        if (permission !== 'granted') {
          setStatus('off')
          return
        }
        const messaging = await attachPush(account, attempt)
        if (!messaging) return
        messagingRef.current = messaging
        setStatus('on')
      } catch (e) {
        setError(e instanceof Error ? e.message : 'Failed to enable push notifications')
        setStatus('error')
      }
    })()
  }, [account])

  const disable = useCallback(() => {
    const messaging = messagingRef.current
    if (!messaging) return
    setStatus('disabling')
    setError(null)
    void (async () => {
      try {
        const token = localStorage.getItem(TOKEN_KEY) ?? await getToken(messaging, { vapidKey })
        if (token) await unregisterDevice(token)
        await deleteToken(messaging)
        localStorage.removeItem(ENABLED_KEY)
        localStorage.removeItem(TOKEN_KEY)
        messagingRef.current = null
        setStatus('off')
      } catch (e) {
        setError(e instanceof Error ? e.message : 'Failed to turn off push notifications')
        setStatus('error')
      }
    })()
  }, [])

  return (
    <PushNotificationsContext.Provider value={{ status, error, enable, disable }}>
      {children}
    </PushNotificationsContext.Provider>
  )
}

export function usePushNotifications() {
  const context = useContext(PushNotificationsContext)
  if (context === undefined) {
    throw new Error('usePushNotifications must be used within a PushNotificationsProvider')
  }
  return context
}
