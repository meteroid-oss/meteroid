// Home's look, one place: four framed blocks (no frames inside them, only hairlines), the chart
// colour shared by the MRR line and the invoicing bars, and green and red only for a change that
// can go either way.

/** A block's frame: the dashboard card's surface, a 0.5px edge at 12%, 6px corners. */
export const HOME_BOX =
  'mt-dashboard-card overflow-hidden rounded-md border-[0.5px] border-foreground/12 bg-card'

/** A hairline between the parts of a block (columns, rows). */
export const HAIR = 'border-foreground/[0.08]'

/** The hairline between the block's columns that line up across blocks (figures, moves). */
export const HAIR_STRONG = 'border-foreground/12'

/** A block's heading row: its title, and what it adds on the right. */
export const BOX_HEAD =
  'flex items-center justify-between gap-2 px-4 py-3 text-[13.5px] font-medium'

/** The charts' colour: Reports' Recurring Revenue blue (blue-600 light, blue-400 dark), `currentColor` in the SVG. */
export const CHART_COLOR = 'text-blue-600 dark:text-blue-400'

/** A change that went up, or down: the tag tokens. */
export const RISE = 'text-tag-success'
export const FALL = 'text-tag-destructive'

/** The tone of a signed change; neutral at zero. */
export const changeTone = (value: number) => (value > 0 ? RISE : value < 0 ? FALL : '')

/** A section's title row over its block: Overview, Next 30 days. */
export const SECTION_HEAD = 'flex min-h-8 flex-wrap items-center justify-between gap-3'
export const SECTION_TITLE = 'text-[15px] font-medium'
