import { Button, Skeleton, cn } from '@md/ui'
import { Plus } from 'lucide-react'
import { ReactNode } from 'react'

import { PanelEmptyState } from '@/components/empty-state/PanelEmptyState'
import {
  ADD_BUTTON,
  CONTAINER,
  QUIET_BUTTON,
  SECTION_TITLE,
} from '@/features/pricing/lines/editorStyles'

import type { LucideIcon } from 'lucide-react'

/**
 * The parts the customer page's tabs (Entitlements, Credit, Budgets) are built from: a section's
 * 15px heading with its actions, then ONE frame with the rows straight in it (no island inside),
 * grey subhead rows for its groups and its empty state in the frame itself; a usage meter and
 * the add buttons.
 */

/** A section of a tab: its 15px heading (no line under it), its actions on the right. */
export const TabSection = ({
  title,
  actions,
  className,
  children,
}: {
  title: ReactNode
  actions?: ReactNode
  className?: string
  children: ReactNode
}) => (
  <section className={cn('flex flex-col gap-3', className)}>
    <div className="flex min-h-7 flex-wrap items-center justify-between gap-x-3 gap-y-2">
      <h3 className={SECTION_TITLE}>{title}</h3>
      {actions && <div className="flex shrink-0 items-center gap-1.5">{actions}</div>}
    </div>
    {children}
  </section>
)

/** The hairline each part of a frame draws above it. */
export const FRAME_RULE_ABOVE = 'border-t-[0.5px] border-foreground/[0.08]'

/**
 * A section's one frame. Its rows sit straight in it, each drawing the hairline above it (the
 * first one's tucks under the frame's top edge); its groups go under `FrameSubhead` rows.
 */
export const TabFrame = ({ className, children }: { className?: string; children: ReactNode }) => (
  <div className={cn(CONTAINER, 'overflow-hidden', className)}>
    <div className="-mt-px flex flex-col">{children}</div>
  </div>
)

/** A grey 12px subhead row in a frame (a product, a kind of credit), over the rows it names. */
export const FrameSubhead = ({ children }: { children: ReactNode }) => (
  <div
    className={cn(
      FRAME_RULE_ABOVE,
      'flex h-8 items-center gap-1.5 bg-foreground/[0.025] px-3.5 text-xs text-muted-foreground'
    )}
  >
    {children}
  </div>
)

/** A frame's rows under their subhead; a lone unnamed group goes without one. */
export const FrameGroup = ({ label, children }: { label?: ReactNode; children: ReactNode }) => (
  <>
    {label && <FrameSubhead>{label}</FrameSubhead>}
    {children}
  </>
)

/** A frame's empty state, straight in the frame: a centred message and the one action. */
export const FrameEmptyState = ({
  icon,
  title,
  description,
  action,
  tone,
  className,
}: {
  icon?: LucideIcon
  title: ReactNode
  description?: ReactNode
  action?: ReactNode
  /** `destructive` only for a load error. */
  tone?: 'muted' | 'destructive'
  className?: string
}) => (
  <PanelEmptyState
    icon={icon}
    title={title}
    description={description}
    action={action}
    tone={tone}
    className={cn(FRAME_RULE_ABOVE, 'py-10', className)}
  />
)

/** A frame's rows while they load. */
export const FrameSkeleton = ({ rows = 3 }: { rows?: number }) => (
  <div className={cn(FRAME_RULE_ABOVE, 'flex flex-col gap-2 p-3.5')}>
    {Array.from({ length: rows }, (_, i) => (
      <Skeleton key={i} className="h-9 w-full" />
    ))}
  </div>
)

/** The tone of a meter by how full it is: amber from 80%, red at 100%. */
export const meterTone = (pct: number) =>
  pct >= 100 ? 'bg-destructive' : pct >= 80 ? 'bg-warning' : 'bg-success'

/** A usage meter: a 4px track, its fill toned by how full it is unless `tone` says otherwise. */
export const UsageMeter = ({
  pct,
  tone,
  label,
  className,
}: {
  /** 0 to 100 and over; drawn up to 100. Undefined draws the bare track. */
  pct?: number
  /** The fill's background class. */
  tone?: string
  label?: string
  className?: string
}) => (
  <div
    className={cn('h-1 w-full overflow-hidden rounded-full bg-foreground/[0.08]', className)}
    role={label ? 'progressbar' : undefined}
    aria-label={label}
    aria-valuenow={label && pct !== undefined ? Math.round(Math.min(pct, 100)) : undefined}
    aria-valuemin={label ? 0 : undefined}
    aria-valuemax={label ? 100 : undefined}
  >
    {pct !== undefined && (
      <div
        className={cn('h-full rounded-full', tone ?? meterTone(pct))}
        style={{ width: `${Math.min(Math.max(pct, 0), 100)}%` }}
      />
    )}
  </div>
)

/** "+ Add …": the hairline-edged button a section adds with. */
export const AddButton = ({
  label,
  onClick,
  disabled,
  title,
}: {
  label: ReactNode
  onClick: () => void
  disabled?: boolean
  title?: string
}) => (
  <Button
    type="button"
    variant="secondary"
    size="sm"
    hasIcon
    disabled={disabled}
    title={title}
    onClick={onClick}
    className={cn('h-7 pl-1.5 pr-2.5', ADD_BUTTON)}
  >
    <Plus size={14} />
    {label}
  </Button>
)

/** A secondary action beside the add button: muted text, no edge. */
export const QuietButton = ({
  icon,
  children,
  onClick,
  disabled,
  title,
  className,
}: {
  icon?: ReactNode
  children: ReactNode
  onClick: () => void
  disabled?: boolean
  title?: string
  className?: string
}) => (
  <Button
    type="button"
    variant="ghost"
    size="sm"
    hasIcon={!!icon}
    disabled={disabled}
    title={title}
    onClick={onClick}
    className={cn('h-7', QUIET_BUTTON, className)}
  >
    {icon}
    {children}
  </Button>
)
