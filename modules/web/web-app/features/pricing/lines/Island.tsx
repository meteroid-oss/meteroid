import { cn } from '@md/ui'
import { ArrowDown, X } from 'lucide-react'

import {
  ISLAND,
  ISLAND_FOOT,
  ISLAND_LABEL,
  ISLAND_ROW,
  ROW_ICON,
  ROW_MENU,
} from '@/features/pricing/lines/editorStyles'

import type { ReactNode } from 'react'

/** An island of rows: the first row's rule tucked under the island's top edge. */
export const Island = ({
  className,
  children,
  ...props
}: { className?: string; children: ReactNode } & React.HTMLAttributes<HTMLDivElement>) => (
  <div className={cn(ISLAND, className)} {...props}>
    <div className="-mt-px flex flex-col">{children}</div>
  </div>
)

/**
 * A row of an island: its icon, its name over what it is, then its values and actions on the
 * right.
 */
export const IslandRow = ({
  icon,
  title,
  meta,
  muted = false,
  onActivate,
  className,
  children,
}: {
  icon?: ReactNode
  title: ReactNode
  meta?: ReactNode
  /** Left out, removed: the name quieter. */
  muted?: boolean
  /**
   * A click on the row opens it (its panel). Its buttons keep their own; a keyboard reaches it
   * through one of them (e.g. its price).
   */
  onActivate?: () => void
  className?: string
  /** On the right: quantity, price, the row's menu. */
  children?: ReactNode
}) => (
  <div
    className={cn(
      ISLAND_ROW,
      'group',
      onActivate && 'cursor-pointer transition-colors hover:bg-foreground/[0.02]',
      className
    )}
    onClick={
      onActivate &&
      (event => {
        const target = event.target as HTMLElement
        // Not a click in a menu it opened (a portal), nor on one of its own controls.
        if (!event.currentTarget.contains(target)) return
        if (target.closest('button, a, input, [role="menuitem"]')) return
        onActivate()
      })
    }
  >
    {icon && <span className={ROW_ICON}>{icon}</span>}
    <div className="flex min-w-0 flex-1 flex-col">
      <span
        className={cn(
          'truncate text-[13px] font-medium',
          muted ? 'text-muted-foreground' : 'text-foreground'
        )}
      >
        {title}
      </span>
      {meta && <span className="truncate text-xs text-muted-foreground">{meta}</span>}
    </div>
    {children && (
      <div className="flex shrink-0 items-center gap-2.5 whitespace-nowrap tabular-nums">
        {children}
      </div>
    )}
  </div>
)

export const IslandFoot = ({
  className,
  children,
}: {
  className?: string
  children: ReactNode
}) => <div className={cn(ISLAND_FOOT, className)}>{children}</div>

/** A grey label over what it names: "Duration", "Pricing". */
export const IslandLabel = ({ children }: { children: ReactNode }) => (
  <span className={ISLAND_LABEL}>{children}</span>
)

/** A label and what it names, 6px apart. */
export const Labelled = ({ label, children }: { label: ReactNode; children: ReactNode }) => (
  <div className="flex flex-col gap-1.5">
    <IslandLabel>{label}</IslandLabel>
    {children}
  </div>
)

/** Between two containers: a hairline down through a pill that says what happens there. */
export const Connector = ({ children }: { children: ReactNode }) => (
  <div className="relative flex h-14 items-center justify-center">
    <span
      aria-hidden
      className="absolute inset-y-0 left-1/2 border-l-[0.5px] border-foreground/[0.22]"
    />
    <span className="relative flex h-7 items-center gap-1.5 rounded-full border-[0.5px] border-foreground/13 bg-background px-3 text-xs text-muted-foreground [&_b]:font-medium [&_b]:text-foreground">
      <ArrowDown size={13} aria-hidden />
      {children}
    </span>
  </div>
)

/** A group of settings in a container: its grey subhead, then its rows. */
export const SettingsGroup = ({ title, children }: { title?: string; children: ReactNode }) => (
  <div className="py-3 [&+&]:border-t-[0.5px] [&+&]:border-foreground/[0.08]">
    {title && <span className="text-xs text-muted-foreground">{title}</span>}
    <div className="flex flex-col">{children}</div>
  </div>
)

/** A setting: what it is and what it does on the left, its control on the right. */
export const SettingsRow = ({
  label,
  hint,
  htmlFor,
  stacked = false,
  children,
}: {
  label: ReactNode
  hint?: ReactNode
  htmlFor?: string
  /** A wide control (a memo) under the text. */
  stacked?: boolean
  children: ReactNode
}) => (
  <div
    className={cn(
      'flex gap-1.5 py-3',
      stacked ? 'flex-col' : 'flex-col sm:flex-row sm:items-start sm:justify-between sm:gap-6'
    )}
  >
    {/* Beside a control, its label's line sits level with the control's middle (32px high). */}
    <div className={cn('flex min-w-0 flex-col', !stacked && 'sm:pt-[7px]')}>
      <label htmlFor={htmlFor} className="text-[13px] font-medium leading-[18px] text-foreground">
        {label}
      </label>
      {hint && <span className="text-xs text-muted-foreground">{hint}</span>}
    </div>
    {/* A short control (a switch) sits in the same 32px line, centred. */}
    <div
      className={cn(
        'min-w-0',
        !stacked && 'sm:flex sm:min-h-8 sm:w-[240px] sm:shrink-0 sm:flex-col sm:justify-center'
      )}
    >
      {children}
    </div>
  </div>
)

/** A discount the deal carries, a row of its first phase's discounts; × takes it off. */
export const DiscountRow = ({
  icon,
  title,
  meta,
  onRemove,
}: {
  icon: ReactNode
  title: string
  meta: string
  onRemove: () => void
}) => (
  <div data-discount-row className="contents">
    <IslandRow icon={icon} title={title} meta={meta}>
      <button
        type="button"
        onClick={onRemove}
        aria-label={`Remove ${title}`}
        title="Remove"
        className={ROW_MENU}
      >
        <X size={14} />
      </button>
    </IslandRow>
  </div>
)
