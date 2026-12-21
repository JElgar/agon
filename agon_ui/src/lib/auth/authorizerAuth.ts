import { Authorizer, type AuthToken, type User } from '@authorizerdev/authorizer-js'
import { getRuntimeEnv } from '@/utils/runtime-env'
import type { AuthClient, AuthEvent, AuthSession } from './types'

const STORAGE_KEY = 'agon.authorizer.session'
const RESET_PATH = '/reset-password'
/** Refresh this long before the access token expires. */
const REFRESH_MARGIN_MS = 60_000
/** `offline_access` is what makes Authorizer issue a refresh token. */
const SCOPE = ['openid', 'profile', 'email', 'offline_access']

interface StoredSession {
  access_token: string
  refresh_token: string | null
  expires_at: number
  user: AuthSession['user']
}

const env = getRuntimeEnv()

let instance: Authorizer | undefined
/** Built on first use, so the Supabase build never constructs it. */
function authorizerClient() {
  instance ??= new Authorizer({
    authorizerURL: env.VITE_AUTHORIZER_URL,
    redirectURL: window.location.origin,
    clientID: env.VITE_AUTHORIZER_CLIENT_ID,
  })
  return instance
}

const listeners = new Set<(event: AuthEvent, session: AuthSession | null) => void>()
let refreshing: Promise<RefreshResult> | null = null
/** The reset token from an emailed link, held until the new password is set. */
let resetToken: string | null = null

function emit(event: AuthEvent, session: AuthSession | null) {
  listeners.forEach((listener) => listener(event, session))
}

function publicSession(stored: StoredSession | null): AuthSession | null {
  return stored && { access_token: stored.access_token, user: stored.user }
}

function load(): StoredSession | null {
  try {
    const raw = localStorage.getItem(STORAGE_KEY)
    return raw ? (JSON.parse(raw) as StoredSession) : null
  } catch {
    return null
  }
}

function save(stored: StoredSession | null) {
  if (stored) localStorage.setItem(STORAGE_KEY, JSON.stringify(stored))
  else localStorage.removeItem(STORAGE_KEY)
}

function toUser(user: User | null | undefined): AuthSession['user'] | null {
  if (!user) return null
  return {
    id: user.id,
    email: user.email ?? undefined,
    givenName: user.given_name ?? undefined,
    familyName: user.family_name ?? undefined,
    fullName: user.nickname ?? undefined,
  }
}

function fromToken(token: AuthToken, previous?: StoredSession | null): StoredSession | null {
  const user = toUser(token.user) ?? previous?.user
  if (!token.access_token || !user) return null
  return {
    access_token: token.access_token,
    refresh_token: token.refresh_token ?? previous?.refresh_token ?? null,
    expires_at: Date.now() + (token.expires_in ?? 0) * 1000,
    user,
  }
}

type RefreshResult =
  | { kind: 'ok'; session: StoredSession }
  /** Authorizer answered and refused the refresh token: the user must sign in again. */
  | { kind: 'rejected' }
  /** No usable answer (offline, timeout, 5xx): says nothing about the session. */
  | { kind: 'unreachable' }

const REFRESH_TIMEOUT_MS = 10_000
/** Waits between attempts when Authorizer can't be reached. */
const REFRESH_RETRY_DELAYS_MS = [1_000, 2_000, 4_000, 8_000]

function sleep(ms: number) {
  return new Promise((resolve) => setTimeout(resolve, ms))
}

/**
 * Calls the token endpoint directly rather than through the SDK, which
 * reports failures as bare messages with no HTTP status. The status is what
 * separates "Authorizer refused this refresh token" (4xx) from "no usable
 * answer" (network error, timeout, 5xx, 429).
 */
async function refreshOnce(current: StoredSession): Promise<RefreshResult> {
  if (!current.refresh_token) return { kind: 'rejected' }
  let response: Response
  try {
    response = await fetch(`${env.VITE_AUTHORIZER_URL}/oauth/token`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
      body: new URLSearchParams({
        client_id: env.VITE_AUTHORIZER_CLIENT_ID,
        grant_type: 'refresh_token',
        refresh_token: current.refresh_token,
      }).toString(),
      credentials: 'include',
      signal: AbortSignal.timeout(REFRESH_TIMEOUT_MS),
    })
  } catch {
    return { kind: 'unreachable' }
  }
  if (response.status >= 500 || response.status === 429) return { kind: 'unreachable' }
  if (!response.ok) return { kind: 'rejected' }
  const data = (await response.json().catch(() => null)) as AuthToken | null
  const session = data?.access_token ? fromToken({ ...data, user: null }, current) : null
  return session ? { kind: 'ok', session } : { kind: 'rejected' }
}

/** Retries with backoff while Authorizer is unreachable. */
async function refresh(current: StoredSession): Promise<RefreshResult> {
  let result = await refreshOnce(current)
  for (const delay of REFRESH_RETRY_DELAYS_MS) {
    if (result.kind !== 'unreachable') break
    await sleep(delay)
    result = await refreshOnce(current)
  }
  return result
}

function expiringSoon(stored: StoredSession) {
  return stored.expires_at - Date.now() < REFRESH_MARGIN_MS
}

async function currentSession(): Promise<StoredSession | null> {
  const stored = load()
  if (!stored || !expiringSoon(stored)) return stored
  // Concurrent callers share one refresh: a refresh token may be single use.
  refreshing ??= refresh(stored).finally(() => {
    refreshing = null
  })
  const result = await refreshing
  if (result.kind === 'unreachable') {
    // Still offline or Authorizer is down. Keep the account signed in; the
    // app's own requests report the failure and offer a retry.
    return stored
  }
  const next = result.kind === 'ok' ? result.session : null
  save(next)
  emit(next ? 'TOKEN_REFRESHED' : 'SIGNED_OUT', publicSession(next))
  return next
}

/**
 * Sign-in through a provider (Google) ends on Authorizer, which sets its own
 * session cookie and sends the browser back here with `state` and `nonce` on
 * the URL but no tokens. Trade that cookie for tokens once.
 */
async function completeProviderLogin() {
  const params = new URLSearchParams(window.location.search)
  if (!params.has('state') || !params.has('nonce')) return
  params.delete('state')
  params.delete('nonce')
  const query = params.toString()
  window.history.replaceState(
    null,
    '',
    window.location.pathname + (query ? `?${query}` : '') + window.location.hash,
  )
  const { data } = await authorizerClient().getSession(undefined, { scope: SCOPE })
  const stored = data && fromToken(data)
  if (stored) {
    save(stored)
    emit('SIGNED_IN', publicSession(stored))
  }
}

function noteResetLink() {
  if (window.location.pathname !== RESET_PATH) return
  const token = new URLSearchParams(window.location.search).get('token')
  window.history.replaceState(null, '', '/')
  if (!token) return
  resetToken = token
  emit('PASSWORD_RECOVERY', null)
}

let started = false
function start() {
  if (started) return
  started = true
  noteResetLink()
  void completeProviderLogin()
}

function errorMessage(errors: { message: string }[]) {
  return errors[0]?.message
}

export const authorizerAuth: AuthClient = {
  async getSession() {
    start()
    return publicSession(await currentSession())
  },

  onAuthStateChange(callback) {
    start()
    listeners.add(callback)
    void currentSession().then((stored) => {
      if (listeners.has(callback)) callback(stored ? 'SIGNED_IN' : 'SIGNED_OUT', publicSession(stored))
      if (resetToken) callback('PASSWORD_RECOVERY', null)
    })
    return () => {
      listeners.delete(callback)
    }
  },

  async signInWithPassword(email, password) {
    const { data, errors } = await authorizerClient().login({ email, password, scope: SCOPE })
    if (errors.length) return { error: errorMessage(errors) }
    const stored = data && fromToken(data)
    if (!stored) return { error: data?.message ?? 'Sign in failed' }
    save(stored)
    emit('SIGNED_IN', publicSession(stored))
    return {}
  },

  async signUp(email, password) {
    const { data, errors } = await authorizerClient().signup({
      email,
      password,
      confirm_password: password,
      scope: SCOPE,
    })
    if (errors.length) return { error: errorMessage(errors) }
    const stored = data && fromToken(data)
    if (!stored) {
      // Email verification is on: no tokens until the link is opened.
      return { message: data?.message ?? 'Check your email for the confirmation link!' }
    }
    save(stored)
    emit('SIGNED_IN', publicSession(stored))
    return {}
  },

  async signInWithGoogle() {
    // Keep the exact page so the visitor lands back where they started.
    await authorizerClient().oauthLogin('google', undefined, window.location.href)
    return {}
  },

  async requestPasswordReset(email) {
    const { errors } = await authorizerClient().forgotPassword({
      email,
      redirect_uri: window.location.origin + RESET_PATH,
    })
    return { error: errors.length ? errorMessage(errors) : undefined }
  },

  async updatePassword(password) {
    if (!resetToken) return { error: 'This reset link has expired. Request a new one.' }
    const { errors } = await authorizerClient().resetPassword({
      token: resetToken,
      password,
      confirm_password: password,
    })
    if (errors.length) return { error: errorMessage(errors) }
    resetToken = null
    return {}
  },

  async signOut() {
    const stored = load()
    save(null)
    emit('SIGNED_OUT', null)
    if (stored?.refresh_token) {
      await authorizerClient().revokeToken({ refresh_token: stored.refresh_token })
    }
    // Ends Authorizer's own cookie session too, so the next provider login
    // asks again.
    await authorizerClient().logout({ Authorization: `Bearer ${stored?.access_token ?? ''}` })
  },
}
