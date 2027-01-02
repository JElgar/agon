import { getRuntimeEnv } from '@/utils/runtime-env'
import { authorizerAuth } from './authorizerAuth'
import { supabaseAuth } from './supabaseAuth'

export type { AuthClient, AuthEvent, AuthSession, AuthUser } from './types'

/** Authorizer when `VITE_AUTHORIZER_URL` is set for this environment, Supabase otherwise. */
export const auth = getRuntimeEnv().VITE_AUTHORIZER_URL ? authorizerAuth : supabaseAuth
