import { Button } from '@/components/ui/button'
import { sportLabel, type MatchType } from '@/lib/sports'

/** One sport at a time: which sport the stats on the page are for. */
export function SportPills({
  sports,
  value,
  onChange,
}: {
  sports: MatchType[]
  value: MatchType | undefined
  onChange: (sport: MatchType) => void
}) {
  return (
    <div role="group" aria-label="Sport" className="flex flex-wrap gap-2">
      {sports.map((s) => (
        <Button
          key={s}
          shape="pill"
          size="sm"
          variant={s === value ? 'default' : 'outline'}
          aria-pressed={s === value}
          className={
            s === value
              ? 'h-9 bg-foreground px-3.5 text-sm text-background hover:bg-foreground/90'
              : 'h-9 bg-card px-3.5 text-sm'
          }
          onClick={() => onChange(s)}
        >
          {sportLabel(s)}
        </Button>
      ))}
    </div>
  )
}
