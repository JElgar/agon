import { useQuery } from '@tanstack/react-query'
import { currentUserQuery } from './useCurrentUser'

/**
 * Whether the signed-in account has admin-panel access. Derived from
 * `/users/me`'s `is_admin` off the shared `['users-me']` cache entry, so it
 * costs no request of its own.
 *
 * This only gates which UI renders; the server enforces the real check on
 * every `/admin/...` request regardless of what this returns.
 */
export function useIsAdmin(): boolean {
  const { data } = useQuery({
    ...currentUserQuery,
    select: (user) => user?.is_admin ?? false,
    staleTime: 5 * 60 * 1000,
  })
  return data ?? false
}
