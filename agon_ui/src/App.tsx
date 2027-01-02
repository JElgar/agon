import { lazy, Suspense, useEffect, useState } from 'react'
import {
  BrowserRouter,
  Routes,
  Route,
  Navigate,
  Link,
  useLocation,
} from 'react-router-dom'
import { Bell, Search, Shield } from 'lucide-react'
import { AuthProvider, useAuth } from '@/hooks/useAuth'
import { PushNotificationsProvider } from '@/hooks/usePushNotifications'
import { ForgotPasswordForm } from '@/components/auth/ForgotPasswordForm'
import { SetNewPasswordForm } from '@/components/auth/SetNewPasswordForm'
import { LoginForm } from '@/components/auth/LoginForm'
import { CreateProfileForm } from '@/components/auth/CreateProfileForm'
import { InvitePreviewBanner } from '@/components/auth/InvitePreviewBanner'
import { IosInstallBanner } from '@/components/IosInstallBanner'
import { OfflineBanner } from '@/components/OfflineBanner'
import { PullToRefresh } from '@/components/PullToRefresh'
import { MobileBottomNav } from '@/components/MobileBottomNav'
import { DesktopNav } from '@/components/DesktopNav'
import { TabletHeader, TabletFloatingNav } from '@/components/TabletNav'
import { Logo } from '@/components/agon/Logo'
import { Button } from '@/components/ui/button'
import { ThemeProvider } from '@/hooks/useTheme'
import { useUnreadNotificationsCount } from '@/hooks/useUnreadCount'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { fetchClient } from '@/lib/api-client'
import { FeedPage } from '@/pages/FeedPage'
import { BrowseMatchesPage } from '@/pages/BrowseMatchesPage'
import { ProfilePage } from '@/pages/ProfilePage'
import { LogMatchPage } from '@/pages/LogMatchPage'
import { MatchDetailPage } from '@/pages/MatchDetailPage'
import { EditMatchPage } from '@/pages/EditMatchPage'
import { MatchSeriesPage } from '@/pages/MatchSeriesPage'
import { LiveScoringSetupPage } from '@/pages/LiveScoringSetupPage'
import { LiveScoringPage } from '@/pages/LiveScoringPage'
import { NotificationsPage } from '@/pages/NotificationsPage'
import { UserSearchPage } from '@/pages/UserSearchPage'
import { FollowListPage } from '@/pages/FollowListPage'
import { SportStatsPage } from '@/pages/SportStatsPage'
import { AcceptInvitePage } from '@/pages/AcceptInvitePage'
import { JoinMatchPage } from '@/pages/JoinMatchPage'
import { OAuthConsentPage } from '@/pages/OAuthConsentPage'
import { JoinTournamentPage } from '@/pages/JoinTournamentPage'
import { PairDevicePage } from '@/pages/PairDevicePage'
import { PairedDevicesPage } from '@/pages/PairedDevicesPage'
import { MatchRecordingPage } from '@/pages/MatchRecordingPage'
import { YoutubeConnectionPage } from '@/pages/YoutubeConnectionPage'
import { TeamsPage } from '@/pages/TeamsPage'
import { TeamPage } from '@/pages/TeamPage'
import { TeamInvitesPage } from '@/pages/TeamInvitesPage'
import { TeamMatchesPage } from '@/pages/TeamMatchesPage'
import { TeamLeaderboardPage } from '@/pages/TeamLeaderboardPage'
import { TeamLeaguePage } from '@/pages/TeamLeaguePage'
import { TeamFriendliesPage } from '@/pages/TeamFriendliesPage'
import { TeamSquadPage } from '@/pages/TeamSquadPage'
import { TeamSettingsPage } from '@/pages/TeamSettingsPage'
import { CreateTeamPage } from '@/pages/CreateTeamPage'
import { FindTeamPage } from '@/pages/FindTeamPage'
import { useIsAdmin } from '@/hooks/useIsAdmin'
import { currentUserQuery } from '@/hooks/useCurrentUser'
import { CreatePage } from '@/pages/CreatePage'
import { CreateTournamentPage } from '@/pages/CreateTournamentPage'
import { TournamentPage } from '@/pages/TournamentPage'
import { TournamentEntriesPage } from '@/pages/TournamentEntriesPage'
import {
  getPendingInvite,
  setPendingInvite,
  type PendingInvite,
} from '@/lib/pendingInvite'
import { getHasProfileCache, setHasProfileCache } from '@/lib/profileGateCache'
import { useLiveContext } from '@/hooks/useLiveScore'
import { startLiveUploads } from '@/lib/liveQueue'
import { useOnlineStatus } from '@/hooks/useOnlineStatus'
import { identifyPosthogUser } from '@/lib/posthog'

// Loaded on demand: only admins ever open the admin panel, and the legal
// pages are mostly reached from outside links, so neither belongs in the
// bundle every user downloads on startup.
const AdminLayout = lazy(() =>
  import('@/pages/admin/AdminLayout').then((m) => ({ default: m.AdminLayout })),
)
const AdminUsersPage = lazy(() =>
  import('@/pages/admin/AdminUsersPage').then((m) => ({ default: m.AdminUsersPage })),
)
const AdminMatchesPage = lazy(() =>
  import('@/pages/admin/AdminMatchesPage').then((m) => ({ default: m.AdminMatchesPage })),
)
const AdminOpenSearchPage = lazy(() =>
  import('@/pages/admin/AdminOpenSearchPage').then((m) => ({ default: m.AdminOpenSearchPage })),
)
const PrivacyPolicyPage = lazy(() =>
  import('@/pages/legal/PrivacyPolicyPage').then((m) => ({ default: m.PrivacyPolicyPage })),
)
const TermsOfServicePage = lazy(() =>
  import('@/pages/legal/TermsOfServicePage').then((m) => ({ default: m.TermsOfServicePage })),
)

/** Full-screen centered content, used for the loading / error / auth gates. */
function CenteredMessage({ children }: { children: React.ReactNode }) {
  return (
    <div className="min-h-screen flex items-center justify-center">{children}</div>
  )
}

/** Uploads live scoring left on this device, whichever page is open. */
function LiveQueueUploads() {
  const { account, queryClient } = useLiveContext()
  useEffect(() => startLiveUploads({ account, queryClient }), [account, queryClient])
  return null
}

/** Gates an `/admin/...` route on `useIsAdmin`. Purely a UX nicety — the
 *  server enforces the real check on every `/admin/...` request regardless
 *  of what renders here. */
function AdminRoute({ children }: { children: React.ReactNode }) {
  const isAdmin = useIsAdmin()
  if (!isAdmin) {
    return <Navigate to="/feed" replace />
  }
  return <>{children}</>
}

/** Placeholder for a page not yet built in the rewrite. */
function ComingSoon({ title }: { title: string }) {
  return (
    <div className="text-center py-16">
      <h2 className="text-xl font-semibold mb-2">{title}</h2>
      <p className="text-muted-foreground">This page is being rebuilt.</p>
    </div>
  )
}

/** The signed-in chrome: a fixed sidebar at the desktop breakpoint (`xl`,
 *  ≥1280px), a top bar + floating pill nav at the tablet breakpoint
 *  (`md`–`xl`, ~768–1279px), and a top bar + bottom tab bar below that,
 *  wrapping the routed content. */
/** Match detail pages and the log-match flow each pin their own action bar
 *  (`PinnedActionBar`: "Give kudos" / RSVP / Continue) to the bottom of the
 *  screen; the bottom tab bar would just compete with it for the same strip
 *  of screen, so it's hidden on those pages (`/matches/new` and
 *  `/matches/:matchId`, but not `/matches/search` or `/matches/scheduled`,
 *  which have no pinned bar of their own). */
function hasPinnedActionBar(pathname: string): boolean {
  return (
    /^\/matches\/(?!search$|scheduled$)[^/]+$/.test(pathname) ||
    /^\/tournaments\/(?!new$)[^/]+$/.test(pathname)
  )
}

function AppShell({ onSignOut }: { onSignOut: () => void }) {
  const { data: unread } = useUnreadNotificationsCount()
  const isAdmin = useIsAdmin()
  const location = useLocation()
  const showMobileBottomNav = !hasPinnedActionBar(location.pathname)
  const isLiveScoring = /\/live(\/|$)/.test(location.pathname)

  return (
    <div className="min-h-screen bg-background">
      <PullToRefresh disabled={isLiveScoring} />
      <DesktopNav unread={unread} onSignOut={onSignOut} />
      <div className="min-h-screen xl:pl-[248px]">
        {/* Mobile top bar: brand + quick links to the two nav destinations
              that don't fit the bottom tab bar, plus (for an admin account)
              the only way into the admin panel below the desktop sidebar's
              own breakpoint. Replaced by `TabletHeader` at `md`, and by the
              sidebar's own nav at `xl`. */}
          <header className="sticky top-0 z-10 flex h-16 items-center justify-between border-b bg-background/95 px-4 backdrop-blur supports-[backdrop-filter]:bg-background/80 md:hidden">
            <Logo />
            <div className="flex items-center gap-2">
              {isAdmin && (
                <Button variant="ghost" size="icon" className="rounded-full bg-card" asChild>
                  <Link to="/admin" aria-label="Admin">
                    <Shield className="size-5" />
                  </Link>
                </Button>
              )}
              <Button variant="ghost" size="icon" className="rounded-full bg-card" asChild>
                <Link to="/search" aria-label="Find people">
                  <Search className="size-5" />
                </Link>
              </Button>
              <Button
                variant="ghost"
                size="icon"
                className="relative rounded-full bg-card"
                asChild
              >
                <Link to="/notifications" aria-label="Notifications">
                  <Bell className="size-5" />
                  {!!unread && unread > 0 && (
                    <span className="absolute right-2 top-2 size-2 rounded-full bg-primary" />
                  )}
                </Link>
              </Button>
            </div>
          </header>

          <TabletHeader unread={unread} />

          <main className="container mx-auto px-4 py-8 pb-28 md:pb-32 xl:pb-8">
            <IosInstallBanner />
          <Routes>
          <Route path="/" element={<HomeRedirect />} />
          <Route path="/feed" element={<FeedPage />} />
          <Route path="/create" element={<CreatePage />} />
          <Route path="/matches/new" element={<LogMatchPage />} />
          <Route
            path="/matches/scheduled"
            element={<Navigate to="/matches" replace />}
          />
          <Route path="/matches" element={<BrowseMatchesPage />} />
          <Route path="/matches/search" element={<BrowseMatchesPage />} />
          <Route path="/matches/:matchId" element={<MatchDetailPage />} />
          <Route path="/matches/:matchId/edit" element={<EditMatchPage />} />
          <Route path="/match-series/:seriesId" element={<MatchSeriesPage />} />
          <Route path="/matches/:matchId/live/setup" element={<LiveScoringSetupPage />} />
          <Route path="/matches/:matchId/live" element={<LiveScoringPage />} />
          <Route path="/matches/:matchId/record" element={<MatchRecordingPage />} />
          <Route path="/teams" element={<TeamsPage />} />
          <Route path="/teams/new" element={<CreateTeamPage />} />
          <Route path="/teams/find" element={<FindTeamPage />} />
          <Route path="/teams/:teamId" element={<TeamPage />} />
          <Route path="/teams/:teamId/invites" element={<TeamInvitesPage />} />
          <Route path="/teams/:teamId/squad" element={<TeamSquadPage />} />
          <Route path="/teams/:teamId/settings" element={<TeamSettingsPage />} />
          <Route path="/teams/:teamId/matches" element={<TeamMatchesPage />} />
          <Route path="/teams/:teamId/leaderboard" element={<TeamLeaderboardPage />} />
          <Route path="/teams/:teamId/league/:tournamentId" element={<TeamLeaguePage />} />
          <Route path="/teams/:teamId/friendlies" element={<TeamFriendliesPage kind="friendly" />} />
          <Route path="/teams/:teamId/squad-games" element={<TeamFriendliesPage kind="squad" />} />
          <Route path="/tournaments/new" element={<CreateTournamentPage />} />
          <Route path="/tournaments/:tournamentId" element={<TournamentPage />} />
          <Route path="/tournaments/:tournamentId/entries" element={<TournamentEntriesPage />} />
          <Route path="/notifications" element={<NotificationsPage />} />
          <Route path="/invitations" element={<ComingSoon title="Invitations" />} />
          <Route path="/invite/:token" element={<AcceptInvitePage />} />
          <Route path="/join/:token" element={<JoinMatchPage />} />
          <Route path="/join-tournament/:token" element={<JoinTournamentPage />} />
          <Route path="/pair" element={<PairDevicePage />} />
          <Route path="/oauth/consent" element={<OAuthConsentPage />} />
          <Route path="/search" element={<UserSearchPage />} />
          <Route path="/profile" element={<ProfilePage />} />
          <Route path="/devices" element={<PairedDevicesPage />} />
          <Route path="/settings/youtube" element={<YoutubeConnectionPage />} />
          <Route path="/profile/stats/:sport" element={<SportStatsPage />} />
          <Route path="/users/:userId" element={<ProfilePage />} />
          <Route path="/users/:userId/stats/:sport" element={<SportStatsPage />} />
          <Route
            path="/users/:userId/followers"
            element={<FollowListPage mode="followers" />}
          />
          <Route
            path="/users/:userId/following"
            element={<FollowListPage mode="following" />}
          />
          <Route path="*" element={<HomeRedirect />} />
          </Routes>
          </main>

        {showMobileBottomNav && <MobileBottomNav />}
        <TabletFloatingNav />
      </div>
    </div>
  )
}

/**
 * Where "/" (and unknown paths) land. Normally the feed — but if the visitor
 * arrived via an invite, join, or pairing link, the token/code was stashed
 * before login (and survives the OAuth redirect back to the app origin,
 * which drops the path). Once signed in with a profile, send them to
 * accept/join/pair it — `AcceptInvitePage`/`JoinMatchPage`/`PairDevicePage`
 * each clear the pending entry once they've consumed it.
 */
function HomeRedirect() {
  const pending = getPendingInvite()
  return <Navigate to={pending ? pendingLinkPath(pending) : '/feed'} replace />
}

/** The route a pending invite/join/pair entry resolves to. `pair` is a
 *  query-string route (`/pair?code=...`, matching the URL the watch's QR
 *  code/fallback text actually shows), unlike `invite`/`join`'s path-param
 *  routes. */
function pendingLinkPath(pending: PendingInvite): string {
  if (pending.kind === 'pair') {
    return `/pair?code=${encodeURIComponent(pending.token)}`
  }
  return `/${pending.kind}/${pending.token}`
}

/** Extract a pending link (kind + token) from an `/invite/:token` or
 *  `/join/:token` pathname, or a pairing code from `/pair?code=...` — else
 *  null. */
function pendingLinkFromPath(pathname: string, search: string): PendingInvite | null {
  const linkMatch = pathname.match(/^\/(invite|join|join-tournament)\/([^/]+)/)
  if (linkMatch) {
    return { kind: linkMatch[1] as PendingInvite['kind'], token: decodeURIComponent(linkMatch[2]) }
  }
  if (pathname === '/pair') {
    const code = new URLSearchParams(search).get('code')
    if (code) return { kind: 'pair', token: code }
  }
  return null
}

/**
 * Persist an invite/join token or pairing code from `/invite/:token`,
 * `/join/:token`, or `/pair?code=...` the moment it's seen, before the auth
 * gate can swallow the route. Reads the location directly (not
 * `useParams`/`useSearchParams`) so it fires even on the logged-out screen,
 * which renders no `<Routes>`. Lets it survive login — including OAuth,
 * which redirects back to the app origin and loses the path.
 */
function usePendingLinkCapture(): PendingInvite | null {
  const location = useLocation()
  const pending = pendingLinkFromPath(location.pathname, location.search)
  const kind = pending?.kind
  const token = pending?.token
  useEffect(() => {
    if (kind && token) setPendingInvite(kind, token)
  }, [kind, token])
  return pending
}

/** Whether the signed-in account has completed Agon signup. */
type ProfileGate = 'has-profile' | 'needs-profile'

function AuthenticatedApp() {
  const { user, session, signOut, loading: authLoading, recovering, finishRecovery } = useAuth()
  const [forgotPassword, setForgotPassword] = useState(false)

  // Capture an invite/join token (if the visitor arrived via a link) so it
  // survives login. `pendingLink` is the token on the *current* URL, used to
  // preview the invite/join on the logged-out screen.
  const pendingLink = usePendingLinkCapture()
  const isOnline = useOnlineStatus()
  const location = useLocation()
  const queryClient = useQueryClient()

  // Resolve the caller's Agon profile. A 404 means the Supabase account exists
  // but hasn't completed signup (no `/users` record yet) → show profile creation.
  // We use the raw fetch client here (not $api) because the gate decision hinges
  // on the HTTP *status*, which openapi-react-query hides behind the parsed body.
  //
  // `fetchClient.GET` rejects (rather than returning a response) when the
  // request can't reach the network at all — which is exactly what happens on
  // a cold reload while offline. In that case fall back to whether this
  // account had a profile last time it successfully checked, so someone who
  // has already been let into the app isn't dropped back onto an error
  // screen just because they lost connectivity.
  //
  // On success the response also seeds `currentUserQuery`'s cache, so the
  // nav, `useIsAdmin` and the rest of its readers start from this fetch
  // instead of each requesting `/users/me` again.
  const gate = useQuery({
    queryKey: ['profile-gate'],
    enabled: !!session,
    queryFn: async ({ signal }): Promise<ProfileGate> => {
      try {
        const { data, response } = await fetchClient.GET('/users/me', { signal })
        signal.throwIfAborted()
        if (data) {
          queryClient.setQueryData(currentUserQuery.queryKey, data)
          setHasProfileCache(user.id, true)
          identifyPosthogUser(data.profile.id)
          return 'has-profile'
        }
        if (response.status === 404) {
          setHasProfileCache(user.id, false)
          return 'needs-profile'
        }
        throw new Error(`Failed to load profile (${response.status})`)
      } catch (err) {
        if (!isOnline && getHasProfileCache(user.id)) return 'has-profile'
        throw err
      }
    },
  })

  if (authLoading) {
    return <CenteredMessage>Loading…</CenteredMessage>
  }

  if (recovering) {
    return (
      <CenteredMessage>
        <div className="w-full max-w-md">
          <SetNewPasswordForm onDone={finishRecovery} />
        </div>
      </CenteredMessage>
    )
  }

  if (!user) {
    return (
      <CenteredMessage>
        <div className="w-full max-w-md">
          {pendingLink && <InvitePreviewBanner {...pendingLink} />}
          {forgotPassword ? (
            <ForgotPasswordForm onBack={() => setForgotPassword(false)} />
          ) : (
            <LoginForm onForgotPassword={() => setForgotPassword(true)} />
          )}
        </div>
      </CenteredMessage>
    )
  }

  if (gate.isLoading) {
    return <CenteredMessage>Checking your profile…</CenteredMessage>
  }

  if (gate.data === 'needs-profile') {
    return (
      <CenteredMessage>
        <div className="w-full max-w-md">
          {pendingLink && <InvitePreviewBanner {...pendingLink} />}
          <CreateProfileForm
            email={user.email || ''}
            onProfileCreated={() => gate.refetch()}
          />
        </div>
      </CenteredMessage>
    )
  }

  if (gate.isError) {
    return (
      <CenteredMessage>
        <div className="text-center">
          <h2 className="text-xl font-semibold mb-4">Something went wrong</h2>
          <p className="text-muted-foreground mb-4">
            {isOnline
              ? "Couldn't load your profile."
              : "You're offline and don't have a saved profile to show yet."}
          </p>
          <div className="space-x-2">
            <Button onClick={() => gate.refetch()} variant="outline">
              Retry
            </Button>
            <Button onClick={signOut} variant="outline">
              Sign Out
            </Button>
          </div>
        </div>
      </CenteredMessage>
    )
  }

  // The admin panel is its own full-screen layout — rendered here, outside
  // `AppShell`'s chrome entirely, rather than nested inside `AppShell`'s own
  // `<Routes>` (which would leave the main app's sidebar/top bar/bottom nav
  // wrapped around it). `AdminRoute` still gates it on `useIsAdmin`.
  if (location.pathname.startsWith('/admin')) {
    return (
      <AdminRoute>
        <Suspense fallback={<CenteredMessage>Loading…</CenteredMessage>}>
          <Routes>
            <Route path="/admin" element={<AdminLayout />}>
              <Route index element={<Navigate to="/admin/users" replace />} />
              <Route path="users" element={<AdminUsersPage />} />
              <Route path="matches" element={<AdminMatchesPage />} />
              <Route path="opensearch" element={<AdminOpenSearchPage />} />
            </Route>
          </Routes>
        </Suspense>
      </AdminRoute>
    )
  }

  return (
    <PushNotificationsProvider account={user.id}>
      <LiveQueueUploads />
      <AppShell onSignOut={signOut} />
    </PushNotificationsProvider>
  )
}

/** `/privacy` and `/terms` need to be reachable with no account at all (the
 *  Google OAuth branding review and the Garmin Connect IQ store listing both
 *  link to them directly) — so they're routed here, outside `AuthProvider`/
 *  `AuthenticatedApp`'s gating entirely, rather than as routes inside
 *  `AppShell`'s `<Routes>` which only render once signed in. */
function App() {
  return (
    <ThemeProvider defaultTheme="system" storageKey="agon-ui-theme">
      <BrowserRouter>
        <OfflineBanner />
        <Routes>
          <Route
            path="/privacy"
            element={
              <Suspense fallback={<CenteredMessage>Loading…</CenteredMessage>}>
                <PrivacyPolicyPage />
              </Suspense>
            }
          />
          <Route
            path="/terms"
            element={
              <Suspense fallback={<CenteredMessage>Loading…</CenteredMessage>}>
                <TermsOfServicePage />
              </Suspense>
            }
          />
          <Route
            path="*"
            element={
              <AuthProvider>
                <AuthenticatedApp />
              </AuthProvider>
            }
          />
        </Routes>
      </BrowserRouter>
    </ThemeProvider>
  )
}

export default App
