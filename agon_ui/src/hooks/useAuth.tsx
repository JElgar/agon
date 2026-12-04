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
    // Get initial session
    supabase.auth.getSession().then(({ data: { session } }) => {
      setSession(session)
      setUser(session?.user ?? null)
      setLoading(false)
    }).catch(() => {
      // Supabase not configured, continue without auth
      setLoading(false)
    })

    // Listen for auth changes
    try {
      const {
        data: { subscription },
      } = supabase.auth.onAuthStateChange((event, session) => {
        if (event === 'PASSWORD_RECOVERY') setRecovering(true)
        setSession(session)
        setUser(session?.user ?? null)
        setLoading(false)
      })

      return () => subscription.unsubscribe()
    } catch {
      // Supabase not configured, continue without auth
      setLoading(false)
    }
  }, [])

  const signOut = async () => {
    await supabase.auth.signOut()
    resetPosthogUser()
  }

  // TODO Do we want ! here?
  return (
    <AuthContext.Provider value={{ user: user!, session: session!, loading, recovering, finishRecovery: () => setRecovering(false), signOut }}>
      {children}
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
