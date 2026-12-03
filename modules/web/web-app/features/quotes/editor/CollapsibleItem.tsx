import { cn } from '@md/ui'
import { ChevronRight } from 'lucide-react'
import { useState } from 'react'

import { CONTAINER } from '@/features/pricing/lines/editorStyles'

import type { ReactNode } from 'react'

/**
 * An optional part of a deal as one container, folded to its name and what it holds until opened
 * (the invoices' settings, a quote's advanced signing). One 0.5px edge: what it holds draws none
 * of its own. Its body stays mounted while folded (its actions can live in the head).
 */
export const CollapsibleItem = ({
  title,
  summary,
  actions,
  defaultOpen = false,
  flush = false,
  children,
}: {
  title: ReactNode
  /** Under the name: what it holds now ("Finalized automatically · no PO"). */
  summary?: ReactNode
  /** On the right of the head, e.g. its Add. */
  actions?: ReactNode
  defaultOpen?: boolean
  /** A body that draws its own rows (a table, a list): no inset, no frame of its own. */
  flush?: boolean
  children: ReactNode
}) => {
  const [open, setOpen] = useState(defaultOpen)
  return (
    <div className={CONTAINER}>
      <div className="flex items-center gap-3 pr-3.5">
        <button
          type="button"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
          className="flex min-w-0 flex-1 items-center gap-3 rounded-lg py-2.5 pl-3.5 text-left transition-colors hover:bg-foreground/[0.03] focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
        >
          <ChevronRight
            aria-hidden
            size={14}
            className={cn(
              'shrink-0 text-muted-foreground transition-transform',
              open && 'rotate-90'
            )}
          />
          <span className="flex min-w-0 flex-col">
            <span className="text-[13px] font-medium text-foreground">{title}</span>
            {summary && <span className="truncate text-xs text-muted-foreground">{summary}</span>}
          </span>
        </button>
        {actions && <div className="flex shrink-0 items-center gap-2">{actions}</div>}
      </div>
      <div
        className={cn(
          !open && 'hidden',
          flush
            ? // The body's own frame becomes the item's: no border, no rounding of its own.
              'border-t-[0.5px] border-foreground/[0.08] [&>div]:rounded-none [&>div]:border-0 [&_div.rounded-lg]:rounded-none [&_div.rounded-lg]:border-0'
            : 'px-3.5 pb-1'
        )}
      >
        {children}
      </div>
    </div>
  )
}
