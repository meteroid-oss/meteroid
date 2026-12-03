import { Tooltip, TooltipContent, TooltipTrigger, cn } from '@md/ui'
import { ArrowRight } from 'lucide-react'
import { forwardRef } from 'react'
import { Link } from 'react-router'

import { StatStrip } from '@/components/StatStrip'

import type { HTMLAttributes, ReactNode, Ref } from 'react'

export interface KeyFact {
  key: string
  label: ReactNode
  value: ReactNode
  meta?: ReactNode
  tone?: 'default' | 'destructive' | 'warning'
  /** A page in the app the tile leads to. */
  to?: string
  /** Or something on this page it does (scroll to a section). */
  onClick?: () => void
  /** The action, read after the tile by assistive technology, e.g. "View the overdue invoices". */
  actionLabel?: string
  /** Shown on hover, a line each. */
  details?: string[]
}

const TONE = {
  default: 'text-foreground',
  destructive: 'text-destructive',
  warning: 'text-warning',
} as const

/**
 * A subscription's key numbers in one strip, each cell leading to what it is about: what it
 * earns, what it bills next and how, what is left to collect, and when it renews or ends.
 */
export const SubscriptionKeyFacts = ({ facts }: { facts: KeyFact[] }) => (
  <StatStrip label="Key facts">
    {facts.map(fact => (
      <KeyFactTile key={fact.key} fact={fact} />
    ))}
  </StatStrip>
)

const KeyFactTile = ({ fact }: { fact: KeyFact }) => {
  const tile = <KeyFactBody fact={fact} />
  if (!fact.details?.length) return tile
  return (
    <Tooltip>
      <TooltipTrigger asChild>{tile}</TooltipTrigger>
      <TooltipContent className="flex max-w-xs flex-col gap-0.5">
        {fact.details.map(line => (
          <span key={line}>{line}</span>
        ))}
      </TooltipContent>
    </Tooltip>
  )
}

// A tooltip trigger hands the tile its ref and hover handlers.
const KeyFactBody = forwardRef<HTMLElement, { fact: KeyFact } & HTMLAttributes<HTMLElement>>(
  ({ fact, ...rest }, ref) => {
    const actionable = Boolean(fact.to || fact.onClick)
    const body = (
      <>
        <span className="flex items-center justify-between gap-2">
          <span className="truncate text-xs text-muted-foreground">{fact.label}</span>
          {actionable && (
            <ArrowRight
              aria-hidden
              size={13}
              className="shrink-0 text-faint-foreground transition-[translate,color] duration-200 group-hover:translate-x-0.5 group-hover:text-foreground/70 motion-reduce:transition-none"
            />
          )}
        </span>
        <span
          className={cn(
            'truncate font-display text-[21px] leading-7 tabular-nums',
            TONE[fact.tone ?? 'default']
          )}
        >
          {fact.value}
        </span>
        {fact.meta && (
          <span className="min-w-0 truncate text-xs text-muted-foreground">{fact.meta}</span>
        )}
      </>
    )
    // A `Stat` cell's shape, with this tile's own actions (a scroll, a tooltip of details).
    const className = cn(
      'group flex min-w-[200px] flex-1 basis-[200px] flex-col gap-1 border-l-[0.5px] border-t-[0.5px] border-foreground/13 px-4 py-3.5 text-left',
      actionable &&
        'transition-colors hover:bg-foreground/[0.025] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring'
    )
    if (fact.to)
      return (
        <Link {...rest} ref={ref as Ref<HTMLAnchorElement>} to={fact.to} className={className}>
          {body}
          {fact.actionLabel && <span className="sr-only">{fact.actionLabel}</span>}
        </Link>
      )
    if (fact.onClick)
      return (
        <button
          {...rest}
          ref={ref as Ref<HTMLButtonElement>}
          type="button"
          onClick={fact.onClick}
          className={className}
        >
          {body}
          {fact.actionLabel && <span className="sr-only">{fact.actionLabel}</span>}
        </button>
      )
    return (
      <div {...rest} ref={ref as Ref<HTMLDivElement>} className={className}>
        {body}
      </div>
    )
  }
)
KeyFactBody.displayName = 'KeyFactBody'
