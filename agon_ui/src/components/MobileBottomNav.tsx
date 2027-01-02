import { Link, useLocation, useNavigate } from 'react-router-dom'
import { CalendarDays, Home, Plus, User, Users, type LucideIcon } from 'lucide-react'
import { cn } from '@/lib/utils'
import { isMatchesTab } from '@/lib/navTabs'

/**
 * The mobile navigation: a fixed bottom tab bar replacing the sidebar sheet
 * on small screens, where a slide-in panel is an awkward reach. Feed · Teams
 * · ＋ · Matches · Profile, with the ＋ (create) centred. Matches is the
 * browse-matches page (`/matches`); search and notifications live behind
 * the icons in the mobile top bar. Hidden at the `md` breakpoint, where the
 * tablet/desktop navs take over, and on match detail pages, which pin their
 * own action bar to the bottom instead (see `hasPinnedActionBar` in
 * `App.tsx`).
 */
export function MobileBottomNav() {
  const location = useLocation()
  const navigate = useNavigate()
  const path = location.pathname

  return (
    <nav className="fixed inset-x-0 bottom-0 z-20 bg-card/95 backdrop-blur supports-[backdrop-filter]:bg-card/80 md:hidden">
      <div
        className="mx-auto flex max-w-xl items-center justify-around px-3"
        style={{ paddingBottom: 'env(safe-area-inset-bottom)' }}
      >
        <Tab to="/feed" label="Feed" icon={Home} active={path === '/feed'} />
        <Tab to="/teams" label="Teams" icon={Users} active={path.startsWith('/teams')} />

        <button
          type="button"
          onClick={() => navigate('/create')}
          aria-label="Create"
          className="-mt-6 flex size-14 shrink-0 items-center justify-center rounded-full bg-primary text-primary-foreground shadow-lg ring-4 ring-background transition-transform active:scale-95"
        >
          <Plus className="size-6" />
        </button>

        <Tab to="/matches" label="Matches" icon={CalendarDays} active={isMatchesTab(path)} />
        <Tab to="/profile" label="Profile" icon={User} active={path === '/profile'} />
      </div>
    </nav>
  )
}

function Tab({
  to,
  label,
  icon: Icon,
  active,
}: {
  to: string
  label: string
  icon: LucideIcon
  active: boolean
}) {
  return (
    <Link
      to={to}
      aria-current={active ? 'page' : undefined}
      className={cn(
        'flex flex-1 flex-col items-center gap-0.5 py-2 text-[11px] font-medium',
        active ? 'text-primary' : 'text-muted-foreground',
      )}
    >
      <Icon className="size-5" />
      {label}
    </Link>
  )
}
