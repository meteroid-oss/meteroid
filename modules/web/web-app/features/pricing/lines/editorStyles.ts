import { cn } from '@md/ui'

import { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'

/**
 * The deal editor's surfaces, shared by a new subscription and a quote (and the phases module):
 * a container on the page, islands of rows inside it, the buttons that add to them.
 */

/** A container on the page: a trial, a phase, the billing frame. White at 4.5% in dark. */
export const CONTAINER = 'rounded-lg border-[0.5px] border-foreground/13 bg-contained'

/**
 * An island of rows inside a container: products, discounts, a minimum. Its rows each draw the
 * rule above them; the island's first hides under its edge (see `Island`), wherever the rows come
 * from (a module portals some in).
 */
export const ISLAND = cn(
  'overflow-hidden rounded-md border-[0.5px] border-foreground/[0.092] bg-inset',
  'shadow-[0_1px_1px_rgb(0_0_0/0.03)] dark:shadow-[0_1px_1px_rgb(0_0_0/0.13)]'
)

/** One row of an island: 48px at least, 14px in, the hairline above it. */
export const ISLAND_ROW =
  'flex min-h-12 items-center gap-3 border-t-[0.5px] border-foreground/[0.08] py-2 pl-3.5 pr-2'

/** An island's foot: the buttons that add to it, under the rule above it. */
export const ISLAND_FOOT = 'flex flex-wrap gap-1.5 border-t-[0.5px] border-foreground/[0.08] p-2'

/** A button with a leading +: a hairline edge and a 1px drop under it. */
export const ADD_BUTTON = cn(
  'border-[0.5px] border-foreground/13',
  'shadow-[0_1px_1px_rgb(0_0_0/0.04)] dark:shadow-[0_1px_1px_rgb(0_0_0/0.18)]'
)

/** A report's toolbar control outlined as the add buttons: its Filter, its period, its select. */
export const OUTLINED_CONTROL = cn(
  ADD_BUTTON,
  'h-[30px] rounded-md bg-transparent px-2.5 text-foreground hover:bg-foreground/[0.04]'
)

/** A quiet text button (a phase's adds): no edge, no fill, muted until hovered. */
export const QUIET_BUTTON =
  'border-0 bg-transparent px-2 font-normal text-muted-foreground shadow-none hover:bg-transparent hover:text-foreground dark:bg-transparent dark:hover:bg-transparent'

/** The grey label above an island or a control. */
export const ISLAND_LABEL = 'text-xs text-muted-foreground'

/** A section's title on the page: 15px medium, nothing under it. */
export const SECTION_TITLE = 'text-[15px] font-medium leading-6 text-foreground'

/** The icon box at the start of a row. */
export const ROW_ICON =
  'flex size-7 shrink-0 items-center justify-center rounded-md bg-foreground/[0.06] text-muted-foreground [&_svg]:size-[15px]'

/** A row's ⋮: a quiet round button, filled when hovered or open. */
export const ROW_MENU =
  'flex size-7 shrink-0 items-center justify-center rounded-full text-muted-foreground transition-colors hover:bg-foreground/[0.06] hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring data-[state=open]:bg-foreground/[0.06] data-[state=open]:text-foreground'

/** What a price or a minimum is per, by the plan's cadence: "/ month". */
export const PERIOD_WORDS: Record<BillingPeriod, string> = {
  [BillingPeriod.MONTHLY]: 'month',
  [BillingPeriod.QUARTERLY]: 'quarter',
  [BillingPeriod.SEMIANNUAL]: 'half-year',
  [BillingPeriod.ANNUAL]: 'year',
}

/** A segmented control on the app's pill tabs (`mt-tabs`), at the editors' 26px. */
export const SEGMENTED = '[&_.mt-tabs-pill]:h-[26px]'
export const SEGMENT = 'h-[26px] px-[11px] text-[13px]'
/** The smaller one, beside other controls (a preview's Light | Dark). */
export const SEGMENTED_SMALL = '[&_.mt-tabs-pill]:h-6'
export const SEGMENT_SMALL = 'h-6 px-[9px] text-xs'

/**
 * Field tabs (`<TabsList variant="field">`) over several lines, for a list of options that may
 * not fit one: the chip can't slide between lines, so the chosen option wears it itself.
 */
export const FIELD_TABS_WRAP = cn(
  'h-auto max-w-full flex-wrap [&>.mt-field-tabs-chip]:hidden',
  '[&>[role=tab]]:h-7 [&>[role=tab]]:flex-none [&>[role=tab]]:border-[0.5px] [&>[role=tab]]:border-transparent',
  '[&>[role=tab][data-state=active]]:border-foreground/13 [&>[role=tab][data-state=active]]:bg-[var(--field-chip)] [&>[role=tab][data-state=active]]:shadow-[var(--field-chip-shadow)]'
)

/** Field tabs hold a few short options on one line; past four they wrap. */
export const fieldTabsFor = (count: number) => (count > 4 ? FIELD_TABS_WRAP : 'max-w-full')
