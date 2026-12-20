import type { Session } from '@supabase/supabase-js'
import { supabase } from '@/lib/supabase'
import type { AuthClient, AuthSession } from './types'

function toSession(session: Session | null): AuthSession | null {
  if (!session) return null
  const meta = {
    ...session.user.user_metadata,
    ...session.user.identities?.[0]?.identity_data,
  }
  return {
    access_token: session.access_token,
    user: {
      id: session.user.id,
      email: session.user.email,
      givenName: meta.given_name,
      familyName: meta.family_name,
      fullName: meta.name || meta.full_name,
    },
  }
}

export const supabaseAuth: AuthClient = {
  async getSession() {
    const { data } = await supabase.auth.getSession()
    return toSession(data.session)
  },

  onAuthStateChange(callback) {
    const { data } = supabase.auth.onAuthStateChange((event, session) => {
      callback(
        event === 'PASSWORD_RECOVERY' ? 'PASSWORD_RECOVERY' : session ? 'SIGNED_IN' : 'SIGNED_OUT',
        toSession(session),
      )
    })
    return () => data.subscription.unsubscribe()
  },

  async signInWithPassword(email, password) {
    const { error } = await supabase.auth.signInWithPassword({ email, password })
    return { error: error?.message }
  },

  async signUp(email, password) {
    const { error } = await supabase.auth.signUp({
      email,
      password,
      // Keep the exact page (e.g. `/invite/:token`) so confirming the email
      // lands the visitor back where they started.
      options: { emailRedirectTo: window.location.href },
    })
    return error
      ? { error: error.message }
      : { message: 'Check your email for the confirmation link!' }
  },

  async signInWithGoogle() {
    // Keep the exact page rather than the origin, for the same reason as signUp.
    const { error } = await supabase.auth.signInWithOAuth({
      provider: 'google',
      options: { redirectTo: window.location.href },
    })
    return { error: error?.message }
  },

  async requestPasswordReset(email) {
    // The recovery link returns to the app origin; supabase-js picks the
    // recovery session out of the URL and emits PASSWORD_RECOVERY.
    const { error } = await supabase.auth.resetPasswordForEmail(email, {
      redirectTo: window.location.origin,
    })
    return { error: error?.message }
  },

  async updatePassword(password) {
    const { error } = await supabase.auth.updateUser({ password })
    return { error: error?.message }
  },

  async signOut() {
    await supabase.auth.signOut()
  },
}
