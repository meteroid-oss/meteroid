import { cn } from '@md/ui'

import type { ReactNode } from 'react'

// The charge forms' fields, one system (the plan editor's charge editor and the "Configure price"
// panel): 32px, the input fill, a 0.5px edge, 6px corners, 13px text; a currency symbol as a muted
// prefix inside the field, a unit as a muted suffix. Numbers start at the left in a field of their
// own, at the right in a table's column.

/** The field's box: the input inside it carries no edge of its own. */
export const FIELD_BOX = cn(
  'flex h-8 min-w-0 items-center gap-1.5 rounded-md border-[0.5px] border-foreground/[0.14] bg-field px-2.5 text-[13px] text-field-foreground',
  'transition-[border-color,box-shadow] focus-within:border-foreground/25 focus-within:ring-[3px] focus-within:ring-foreground/8',
  // Shown, not edited (a price looked at, its fieldset disabled): a dashed edge and no fill.
  'in-[fieldset:disabled]:border-dashed in-[fieldset:disabled]:bg-transparent in-[fieldset:disabled]:text-muted-foreground'
)

/** The input inside a field's box. */
export const FIELD_INPUT =
  'h-full w-full min-w-0 flex-1 bg-transparent tabular-nums outline-none placeholder:text-field-placeholder disabled:cursor-default'

/** A prefix or a suffix inside the field: "$", "/ month", "% off". */
export const FIELD_AFFIX = 'shrink-0 whitespace-nowrap text-[13px] text-muted-foreground'

/** A select's trigger, as the fields beside it. */
export const FIELD_SELECT =
  'h-8 rounded-md border-[0.5px] border-foreground/[0.14] bg-field font-normal shadow-none'

export const FieldBox = ({
  prefix,
  suffix,
  invalid = false,
  align = 'start',
  className,
  children,
}: {
  prefix?: ReactNode
  suffix?: ReactNode
  invalid?: boolean
  /** `end`: a number in a table's column. */
  align?: 'start' | 'end'
  className?: string
  /** The input, styled with `FIELD_INPUT`. */
  children: ReactNode
}) => (
  <div
    className={cn(
      FIELD_BOX,
      align === 'end' && '[&_input]:text-right',
      invalid && 'border-destructive focus-within:border-destructive',
      className
    )}
  >
    {prefix !== undefined && <span className={FIELD_AFFIX}>{prefix}</span>}
    {children}
    {suffix !== undefined && <span className={FIELD_AFFIX}>{suffix}</span>}
  </div>
)

// --- A table of fields: tiers, levels ---

/** The table's frame: one 0.5px edge, 6px corners; it scrolls sideways where it must. */
export const TABLE_FRAME =
  'overflow-x-auto rounded-md border-[0.5px] border-foreground/[0.13] bg-background'

/** The header band. */
export const TABLE_HEAD =
  'border-b-[0.5px] border-foreground/[0.1] bg-foreground/[0.03] text-xs text-muted-foreground'

/** A header cell; numbers' columns end at the right, over the numbers (the cell's and field's inset). */
export const TABLE_TH = 'h-8 px-4 text-right font-normal'

/** A row's cell. */
export const TABLE_TD = 'px-1.5 py-1.5 align-middle'

/** A row's text where a field would be (a tier's first unit, "and above"): lined up with fields. */
export const TABLE_TEXT =
  'flex h-8 items-center justify-end px-2.5 text-[13px] tabular-nums text-muted-foreground'

/** The column of × buttons, last, fixed. */
export const REMOVE_COL = 'w-9'

/** A quiet button under a table: "+ Add a tier". */
export const TABLE_ADD =
  'inline-flex h-7 items-center gap-1.5 rounded-md px-2 text-[13px] text-muted-foreground transition-colors hover:bg-foreground/[0.04] hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:pointer-events-none disabled:opacity-50'

/** A row's ×, in the last column. */
export const TABLE_REMOVE =
  'flex size-7 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-foreground/[0.06] hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring'

// --- Settings rows: the "Configure price" panel's billing, discount, quantities, name ---

/** A setting: what it is and a muted line on the left, its control (240px) on the right. */
export const PanelRow = ({
  label,
  hint,
  htmlFor,
  wide = false,
  children,
}: {
  label: ReactNode
  hint?: ReactNode
  htmlFor?: string
  /** The control takes the width it needs (field tabs of several choices), 240px at least. */
  wide?: boolean
  children: ReactNode
}) => (
  <div className="flex flex-col gap-2 py-[13px] first:pt-0 last:pb-0 sm:flex-row sm:items-center sm:justify-between sm:gap-6 [&+&]:border-t-[0.5px] [&+&]:border-foreground/[0.08]">
    <div className="flex min-w-0 flex-col gap-0.5">
      {htmlFor ? (
        <label htmlFor={htmlFor} className="text-[13px] font-medium text-foreground">
          {label}
        </label>
      ) : (
        <span className="text-[13px] font-medium text-foreground">{label}</span>
      )}
      {hint && <span className="text-xs text-muted-foreground">{hint}</span>}
    </div>
    <div className={cn('min-w-0 sm:shrink-0', wide ? 'sm:min-w-[240px]' : 'sm:w-[240px]')}>
      {children}
    </div>
  </div>
)

/** A section's settings rows, hairlines between them. */
export const PanelRows = ({ children }: { children: ReactNode }) => (
  <div className="flex flex-col">{children}</div>
)

/** A setting that can't change here, as text where its control would be. */
export const PanelValue = ({ children }: { children: ReactNode }) => (
  <div className="flex h-8 min-w-0 items-center text-[13px] text-foreground sm:justify-end">
    <span className="truncate">{children}</span>
  </div>
)
