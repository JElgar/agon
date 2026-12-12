import { deleteToken, getMessaging, getToken, isSupported, type Messaging } from 'firebase/messaging'
import { firebaseConfig, getFirebaseApp, isFirebaseConfigured, vapidKey } from '@/lib/firebase'
import { supabase } from '@/lib/supabase'

// Store the account that opted in, and the exact registration to detach.
// A browser-wide "true" must never opt the next account in.
export const ENABLED_KEY = 'agon-push-enabled'
export const TOKEN_KEY = 'agon-push-token'

export let generation = 0

export async function detachPush(account: string, accessToken: string) {
  generation++
  try {
    const owner = localStorage.getItem(ENABLED_KEY)
    if (owner !== account && owner !== 'true') return
    const saved = localStorage.getItem(TOKEN_KEY)
    localStorage.removeItem(ENABLED_KEY)
    localStorage.removeItem(TOKEN_KEY)
    // Try both independently. Losing connectivity must not trap a user
    // in their account, and a server failure should still revoke FCM.
    const revoke = async () => {
      if (!isFirebaseConfigured() || !(await isSupported())) return
      const messaging = getMessaging(getFirebaseApp())
      try {
        if (!saved && Notification.permission === 'granted') {
          const { token } = await registerAndGetToken()
          await unregisterForSession(token, accessToken)
        }
      } finally {
        await deleteToken(messaging)
      }
    }
    const cleanup = Promise.allSettled([saved && unregisterForSession(saved, accessToken), revoke()])
    await Promise.race([cleanup, new Promise(resolve => setTimeout(resolve, 3000))])
  } catch {
    console.warn('Could not complete push cleanup')
  }
}

// Use the outgoing account even if another tab has switched identities.
async function unregisterForSession(token: string, accessToken: string) {
  const response = await fetch('/api/devices/unregister', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + accessToken },
    body: JSON.stringify({ push_token: token }),
    keepalive: true,
  })
  if (!response.ok && response.status !== 404) throw new Error('Push cleanup failed')
}

/** Scopes the FCM service worker to its own path so it can coexist with the
 *  PWA's workbox-managed service worker at the root scope — Firebase's own
 *  documented approach for apps that already have another SW controlling '/'.
 *  See public/firebase-messaging-sw.js for the other half of this. */
const SW_SCOPE = '/firebase-cloud-messaging-push-scope'

function swUrl(): string {
  // firebase-messaging-sw.js is a plain static asset, not bundled by Vite, so
  // it can't import src/lib/firebase.ts — pass the (public, client-safe)
  // config on the URL instead; it reads these back off its own registration.
  const params = new URLSearchParams(firebaseConfig)
  return `/firebase-messaging-sw.js?${params.toString()}`
}

async function registerAndGetToken(): Promise<{ messaging: Messaging; token: string }> {
  const registration = await navigator.serviceWorker.register(swUrl(), { scope: SW_SCOPE })
  const messaging = getMessaging(getFirebaseApp())
  // getToken/deleteToken are marked deprecated in favor of the newer
  // register()/onRegistered() FID-based API, but that's a different
  // registration-token model — ours (and the backend's push_token column)
  // is the plain FCM registration token these calls still fully support.
  const token = await getToken(messaging, { vapidKey, serviceWorkerRegistration: registration })
  if (!token) throw new Error('No registration token available')
  return { messaging, token }
}

export async function attachPush(account: string, attempt: number) {
  const { data: { session } } = await supabase.auth.getSession()
  if (attempt !== generation || session?.user.id !== account) return
  const { messaging, token } = await registerAndGetToken()
  if (attempt !== generation) return
  // Remember the exact token before posting so sign-out can detach it
  // even when the server commits but the response is lost.
  localStorage.setItem(TOKEN_KEY, token)
  localStorage.setItem(ENABLED_KEY, account)
  const response = await fetch('/api/devices', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + session.access_token },
    body: JSON.stringify({ push_token: token, platform: 'web' }),
  })
  if (!response.ok) throw new Error('Failed to register this device for push notifications')
  if (attempt !== generation) {
    await unregisterForSession(token, session.access_token)
    return
  }
  return messaging
}
