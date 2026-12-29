import { useEffect, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Search } from 'lucide-react'
import { fetchClient } from '@/lib/api-client'
import type { components } from '@/types/api'
import { TeamCard } from '@/components/agon/TeamCard'
import { SubpageHeader } from '@/components/agon/team/TeamUi'
import { Input } from '@/components/ui/input'

type TeamListItem = components['schemas']['TeamListItem']

const DEBOUNCE_MS = 250

/**
 * Find a team by name (`GET /teams/search`), from the search button on the
 * Teams tab. Each result opens the team's page, where you can follow it.
 */
export function FindTeamPage() {
  const [term, setTerm] = useState('')
  const [debounced, setDebounced] = useState('')

  useEffect(() => {
    const id = setTimeout(() => setDebounced(term.trim()), DEBOUNCE_MS)
    return () => clearTimeout(id)
  }, [term])

  const query = useQuery({
    queryKey: ['team-search', debounced],
    enabled: debounced.length > 0,
    queryFn: async (): Promise<TeamListItem[]> => {
      const { data, error } = await fetchClient.GET('/teams/search', {
        params: { query: { q: debounced, limit: 30 } },
      })
      if (error || !data) throw new Error('Failed to search teams')
      return data.items
    },
  })
  const items = query.data ?? []

  return (
    <div className="mx-auto flex w-full max-w-xl flex-col gap-4">
      <SubpageHeader backTo="/teams" backLabel="Back to teams" title="Find a team" />

      <div className="relative">
        <Search className="pointer-events-none absolute top-1/2 left-3.5 size-4 -translate-y-1/2 text-muted-foreground" />
        <Input
          value={term}
          onChange={(e) => setTerm(e.target.value)}
          placeholder="Search teams by name…"
          className="h-12 rounded-2xl bg-card pl-10"
          autoFocus
          aria-label="Search teams"
        />
      </div>

      {debounced === '' ? null : query.isLoading ? (
        <div className="h-40 animate-pulse rounded-[20px] bg-card" aria-hidden />
      ) : query.isError ? (
        <p className="py-8 text-center text-sm text-muted-foreground">Couldn't search teams.</p>
      ) : items.length === 0 ? (
        <p className="py-8 text-center text-sm text-muted-foreground">
          No teams called “{debounced}”.
        </p>
      ) : (
        <div className="flex flex-col divide-y overflow-hidden rounded-[20px] border bg-card">
          {items.map((t) => (
            <TeamCard key={t.id} team={t} />
          ))}
        </div>
      )}
    </div>
  )
}
