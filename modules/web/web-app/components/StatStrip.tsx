import { Skeleton, cn } from '@md/ui'
import { ArrowRight } from 'lucide-react'
import { ReactNode } from 'react'
import { Link } from 'react-router'

import { CONTAINER } from '@/features/pricing/lines/editorStyles'

/**
 * One figure of a `StatStrip`: a 12px muted label, the value in the display face, a 12px line
 * under it. At least 200px wide; it draws its dividers on its left and top edges, which the strip
 * hides on its own outer edge, so the lines stay whole however the cells wrap. With `to`, the
 * whole cell links there, with a quiet arrow by the label.
 */
export const Stat = ({
  label,
  value,
  hint,
  to,
  loading,
}: {
  label: ReactNode
  value: ReactNode
  hint?: ReactNode
  to?: string
  loading?: boolean
}) => {
  const body = (
    <>
      <div className="flex items-center justify-between gap-2">
        <span className="text-xs text-muted-foreground">{label}</span>
        {to && (
          <ArrowRight
            aria-hidden
            size={13}
            className="text-faint-foreground transition-[translate,color] duration-200 group-hover:translate-x-0.5 group-hover:text-foreground/70 motion-reduce:transition-none"
          />
        )}
      </div>
      {loading ? (
        <div className="flex flex-col gap-2 pt-1">
          <Skeleton height={22} width="60%" />
          <Skeleton height={12} width="80%" />
        </div>
      ) : (
        <>
          <div className="font-display text-[21px] leading-7 text-foreground">{value}</div>
          {hint && <div className="text-xs text-muted-foreground">{hint}</div>}
        </>
      )}
    </>
  )
  const cell =
    'flex min-w-[200px] flex-1 basis-[200px] flex-col gap-1 border-l-[0.5px] border-t-[0.5px] border-foreground/13 px-4 py-3.5'
  return to ? (
    <Link
      to={to}
      className={cn(
        cell,
        'group transition-colors hover:bg-foreground/[0.025] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring'
      )}
    >
      {body}
    </Link>
  ) : (
    <div className={cell}>{body}</div>
  )
}

/** A page's key figures in one container rather than a card each. Cells wrap on narrow screens. */
export const StatStrip = ({
  label,
  className,
  children,
}: {
  /** Names the strip for screen readers. */
  label: string
  className?: string
  children: ReactNode
}) => (
  <div className={cn(CONTAINER, 'min-w-0 overflow-hidden', className)}>
    {/* Pulled up and left, so the cells' dividers on the strip's own edge fall outside it. */}
    <div role="group" aria-label={label} className="-ml-px -mt-px flex flex-wrap">
      {children}
    </div>
  </div>
)
