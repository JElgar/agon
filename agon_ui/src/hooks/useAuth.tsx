import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { detachPush } from '@/lib/pushRegistration'
import { setHasProfileCache } from '@/lib/profileGateCache'
import { createContext, useContext, useEffect, useState } from 'react'
import { auth, type AuthSession, type AuthUser } from '@/lib/auth'
import { TransientApiError } from '@/lib/api-client'
import { resetPosthogUser } from '@/lib/posthog'
import { clearResults, restoreResults, saveResults } from '@/lib/resultsCache'

interface AuthContextType {
  user: AuthUser,
  session: AuthSession,
  loading: boolean
  /** True after the user opens a password-recovery email link, until they set a new password. */
  recovering: boolean
  finishRecovery: () => void
  signOut: () => Promise<void>
}

const AuthContext = createContext<AuthContextType | undefined>(undefined)

export function AuthProvider({ children }: { children: React.ReactNode }) {
  const [user, setUser] = useState<AuthUser | null>(null)
  const [session, setSession] = useState<AuthSession | null>(null)
  const [loading, setLoading] = useState(true)
  const [recovering, setRecovering] = useState(false)

  useEffect(() => {
    // The provider reports the current session on subscribe too. Avoid
    // racing a second session lookup against a sign-out or account switch
    // from another tab.
    let previous: AuthSession | null = null
    return auth.onAuthStateChange((event, next) => {
      // A reset link opened while signed out carries no session.
      if (event === 'PASSWORD_RECOVERY' && !next) {
        setRecovering(true)
        setLoading(false)
        return
      }
      if (previous && previous.user.id !== next?.user.id) {
        const outgoing = previous
        clearLocalState(outgoing.user.id)
        // The originating tab normally detached before signing out. This
        // also handles session expiry without calling the provider in its callback.
        void detachPush(outgoing.user.id, outgoing.access_token)
        setRecovering(false)
      }
      previous = next
      if (event === 'PASSWORD_RECOVERY') setRecovering(true)
      setSession(next)
      setUser(next?.user ?? null)
      setLoading(false)
    })
  }, [])

  const signOut = async () => {
    if (session) {
      await detachPush(session.user.id, session.access_token)
      clearLocalState(session.user.id)
    }
    await auth.signOut()
  }

  // TODO Do we want ! here?
  return (
    <AuthContext.Provider value={{ user: user!, session: session!, loading, recovering, finishRecovery: () => setRecovering(false), signOut }}>
      <AccountQueries key={user?.id ?? "guest"} account={user?.id ?? "guest"}>{children}</AccountQueries>
    </AuthContext.Provider>
  )
}

export function useAuth() {
  const context = useContext(AuthContext)
  if (context === undefined) {
    throw new Error('useAuth must be used within an AuthProvider')
  }
  return context
}

function clearLocalState(account: string) {
  resetPosthogUser()
  clearResults(account)
  setHasProfileCache(account, false)
  if ('caches' in window) void caches.delete('api-cache').catch(() => {})
}

// An old mutation may finish after sign-out. It only holds the previous
// client, so it cannot repopulate the next account's cache.
function AccountQueries({ account, children }: { account: string; children: React.ReactNode }) {
  const [client] = useState(() => {
      const client = new QueryClient({
        defaultOptions: {
          queries: {
            // Retry with backoff when there was no usable answer (no network,
            // timeout, gateway error). A normal API error is final.
            retry: (failures, error) =>
              failures < 4 &&
              (error instanceof TypeError ||
                error instanceof TransientApiError ||
                (error instanceof DOMException && error.name === 'TimeoutError')),
            retryDelay: (failures) => 1000 * 2 ** failures,
          },
        },
      })
      restoreResults(client, account)
      return client
  })
  // Stops saving before the clear below, which would otherwise be saved too.
  useEffect(() => saveResults(client, account), [client, account])
  useEffect(() => () => client.clear(), [client])
  return <QueryClientProvider client={client}>{children}</QueryClientProvider>
}
