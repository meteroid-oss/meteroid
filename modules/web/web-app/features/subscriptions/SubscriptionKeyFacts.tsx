import { cn } from '@md/ui'
import { ArrowUpRight } from 'lucide-react'
import { Link } from 'react-router'

import type { ReactNode } from 'react'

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
}

const TONE = {
  default: 'text-foreground',
  destructive: 'text-destructive',
  warning: 'text-warning',
} as const

/**
 * A subscription's key numbers, each a tile that leads to what it is about: what it earns, what
 * it bills next and how, what is left to collect, and when it renews or ends. The details stay in
 * the sections below; the tiles are the overview and the way in.
 */
export const SubscriptionKeyFacts = ({ facts }: { facts: KeyFact[] }) => (
  <div
    className={cn(
      'grid grid-cols-1 gap-3 sm:grid-cols-2',
      facts.length >= 4 ? 'xl:grid-cols-4' : facts.length === 3 && 'xl:grid-cols-3'
    )}
  >
    {facts.map(fact => (
      <KeyFactTile key={fact.key} fact={fact} />
    ))}
  </div>
)

const KeyFactTile = ({ fact }: { fact: KeyFact }) => {
  const actionable = Boolean(fact.to || fact.onClick)
  const body = (
    <>
      <span className="flex items-center justify-between gap-2">
        <span className="truncate text-xs leading-none text-foreground/60">{fact.label}</span>
        {actionable && (
          <ArrowUpRight
            aria-hidden
            className="size-3.5 shrink-0 text-faint-foreground transition-colors group-hover:text-foreground"
          />
        )}
      </span>
      <span
        className={cn(
          'mt-3 truncate font-display text-[19px] leading-none tabular-nums',
          TONE[fact.tone ?? 'default']
        )}
      >
        {fact.value}
      </span>
      {fact.meta && (
        <span className="mt-2 min-w-0 truncate text-xs leading-4 text-muted-foreground">
          {fact.meta}
        </span>
      )}
    </>
  )
  const className = cn(
    'group flex min-w-0 flex-col rounded-lg border-[0.5px] border-foreground/12 bg-foreground/[0.03] p-4 text-left',
    actionable &&
      'transition-colors hover:border-foreground/20 hover:bg-foreground/[0.05] focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring'
  )
  if (fact.to)
    return (
      <Link to={fact.to} className={className}>
        {body}
        {fact.actionLabel && <span className="sr-only">{fact.actionLabel}</span>}
      </Link>
    )
  if (fact.onClick)
    return (
      <button type="button" onClick={fact.onClick} className={className}>
        {body}
        {fact.actionLabel && <span className="sr-only">{fact.actionLabel}</span>}
      </button>
    )
  return <div className={className}>{body}</div>
}
