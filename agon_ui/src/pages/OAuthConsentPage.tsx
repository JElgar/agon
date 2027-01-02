import { useState } from 'react'
import { useSearchParams } from 'react-router-dom'
import { useMutation, useQuery } from '@tanstack/react-query'
import { KeyRound } from 'lucide-react'
import { scopeInfos } from '@/lib/agonCore'
import { supabase } from '@/lib/supabase'
import { Button } from '@/components/ui/button'
import { LinkLandingCard } from '@/components/agon/LinkLandingCard'

/**
 * The consent screen for a third-party app (an API integration or an MCP
 * client) asking to act on the signed-in user's behalf. Supabase's OAuth
 * server sends the browser here as `/oauth/consent?authorization_id=...`
 * after the client starts an authorization; approving or denying sends the
 * browser on to the client's redirect URL.
 *
 * What an approved client can do is the Agon scopes it asked for (the
 * `Scope` table in `agon_core`); anything else it asks for, such as
 * `openid`, grants nothing.
 */

export function OAuthConsentPage() {
  const [searchParams] = useSearchParams()
  const authorizationId = searchParams.get('authorization_id')
  const [redirecting, setRedirecting] = useState(false)

  const details = useQuery({
    queryKey: ['oauth-authorization', authorizationId],
    enabled: !!authorizationId,
    retry: false,
    queryFn: async () => {
      const { data, error } = await supabase.auth.oauth.getAuthorizationDetails(
        authorizationId!,
      )
      if (error) throw error
      // Already consented: Supabase hands back the redirect straight away.
      if (!('authorization_id' in data)) {
        window.location.href = data.redirect_url
        return null
      }
      return data
    },
  })

  // The scopes' wording comes from agon_core, the table the API enforces.
  const scopes = useQuery({ queryKey: ['agon-scopes'], queryFn: scopeInfos })

  const decide = useMutation({
    mutationFn: async (approve: boolean) => {
      const { data, error } = approve
        ? await supabase.auth.oauth.approveAuthorization(authorizationId!, {
            skipBrowserRedirect: true,
          })
        : await supabase.auth.oauth.denyAuthorization(authorizationId!, {
            skipBrowserRedirect: true,
          })
      if (error) throw error
      setRedirecting(true)
      window.location.href = data.redirect_url
    },
  })

  if (!authorizationId || details.isError) {
    return (
      <LinkLandingCard
        icon={<KeyRound className="size-7" />}
        heading="This request has expired"
        description="Go back to the app you were connecting and start again."
      />
    )
  }

  if (scopes.isError) {
    return (
      <LinkLandingCard
        icon={<KeyRound className="size-7" />}
        heading="Something went wrong"
        description="Reload the page to try again."
      />
    )
  }

  if (details.isLoading || scopes.isLoading || !details.data) {
    return <LinkLandingCard description="Loading…" />
  }

  const { client, user } = details.data
  const busy = decide.isPending || redirecting
  const asked = (details.data.scope ?? '').split(/[\s,]+/)
  const requested = (scopes.data ?? []).filter((scope) => asked.includes(scope.name))

  return (
    <LinkLandingCard
      icon={<KeyRound className="size-7" />}
      heading={`Connect ${client.name}?`}
      description={`${client.name} wants to act as ${user.email} on Agon.`}
    >
      {requested.length > 0 ? (
        <ul className="mb-6 w-full list-disc space-y-1 pl-5 text-left text-sm">
          {requested.map((scope) => (
            <li key={scope.name}>{scope.label}</li>
          ))}
        </ul>
      ) : (
        <p className="mb-6 text-left text-sm">
          It won't be able to do anything in Agon.
        </p>
      )}
      <p className="mb-6 text-xs text-muted-foreground">
        It will be sent back to {new URL(details.data.redirect_uri).host}. You
        can only approve apps you trust.
      </p>
      {decide.isError && (
        <p className="mb-3 text-sm text-destructive">Something went wrong. Try again.</p>
      )}
      <Button
        shape="pill"
        size="lg"
        className="w-full"
        disabled={busy}
        onClick={() => decide.mutate(true)}
      >
        {busy ? 'Connecting…' : 'Allow'}
      </Button>
      <Button
        variant="ghost"
        className="mt-2 w-full"
        disabled={busy}
        onClick={() => decide.mutate(false)}
      >
        Deny
      </Button>
    </LinkLandingCard>
  )
}
