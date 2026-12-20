export interface AuthUser {
  /** The token's `sub`, which the API maps to the account. */
  id: string
  email?: string
  /** Name details from the identity provider, used to prefill the profile form. */
  givenName?: string
  familyName?: string
  fullName?: string
}

export interface AuthSession {
  access_token: string
  user: AuthUser
}

export type AuthEvent = 'SIGNED_IN' | 'SIGNED_OUT' | 'TOKEN_REFRESHED' | 'PASSWORD_RECOVERY'

export type AuthResult = { error?: string }

/** What the app needs from a login provider. */
export interface AuthClient {
  getSession(): Promise<AuthSession | null>
  /** Calls back with the current session right away, then on every change. */
  onAuthStateChange(callback: (event: AuthEvent, session: AuthSession | null) => void): () => void
  signInWithPassword(email: string, password: string): Promise<AuthResult>
  /** `message` is shown to the user when set (e.g. to check their email). */
  signUp(email: string, password: string): Promise<AuthResult & { message?: string }>
  signInWithGoogle(): Promise<AuthResult>
  requestPasswordReset(email: string): Promise<AuthResult>
  updatePassword(password: string): Promise<AuthResult>
  signOut(): Promise<void>
}
