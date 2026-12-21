/**
 * Whether `pathname` is the Matches tab (the browse-matches page), as
 * opposed to a single match (`/matches/:id`) or the log-match flow.
 * `/matches/search` and `/matches/scheduled` are its older addresses.
 */
export function isMatchesTab(pathname: string): boolean {
  return pathname === '/matches' || pathname === '/matches/search' || pathname === '/matches/scheduled'
}
