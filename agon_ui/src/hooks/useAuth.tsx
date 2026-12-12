import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { detachPush } from '@/lib/pushRegistration'
import { setHasProfileCache } from '@/lib/profileGateCache'
import { createContext, useContext, useEffect, useState } from 'react'
import { supabase } from '@/lib/supabase'
import { resetPosthogUser } from '@/lib/posthog'
import type { Session, User } from '@supabase/supabase-js'

interface AuthContextType {
  user: User,
  session: Session, 
  loading: boolean
  /** True after the user opens a password-recovery email link, until they set a new password. */
  recovering: boolean
  finishRecovery: () => void
  signOut: () => Promise<void>
}

const AuthContext = createContext<AuthContextType | undefined>(undefined)

export function AuthProvider({ children }: { children: React.ReactNode }) {
  const [user, setUser] = useState<User | null>(null)
  const [session, setSession] = useState<Session | null>(null)
  const [loading, setLoading] = useState(true)
  const [recovering, setRecovering] = useState(false)

  useEffect(() => {
    // Supabase emits INITIAL_SESSION too. Avoid racing a second session
    // lookup against a sign-out or account switch from another tab.
    let previous: Session | null = null
    const { data: { subscription } } = supabase.auth.onAuthStateChange((event, next) => {
      if (previous && previous.user.id !== next?.user.id) {
        const outgoing = previous
        clearLocalState(outgoing.user.id)
        // The originating tab normally detached before signing out. This
        // also handles session expiry without calling Supabase in its callback.
        void detachPush(outgoing.user.id, outgoing.access_token)
        setRecovering(false)
      }
      previous = next
      if (event === 'PASSWORD_RECOVERY') setRecovering(true)
      setSession(next)
      setUser(next?.user ?? null)
      setLoading(false)
    })
    return () => subscription.unsubscribe()
  }, [])

  const signOut = async () => {
    if (session) {
      await detachPush(session.user.id, session.access_token)
      clearLocalState(session.user.id)
    }
    await supabase.auth.signOut()
  }

  // TODO Do we want ! here?
  return (
    <AuthContext.Provider value={{ user: user!, session: session!, loading, recovering, finishRecovery: () => setRecovering(false), signOut }}>
      <AccountQueries key={user?.id ?? "guest"}>{children}</AccountQueries>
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
  setHasProfileCache(account, false)
  if ('caches' in window) void caches.delete('api-cache').catch(() => {})
}

// An old mutation may finish after sign-out. It only holds the previous
// client, so it cannot repopulate the next account's cache.
function AccountQueries({ children }: { children: React.ReactNode }) {
  const [client] = useState(() => new QueryClient())
  useEffect(() => () => client.clear(), [client])
  return <QueryClientProvider client={client}>{children}</QueryClientProvider>
}
