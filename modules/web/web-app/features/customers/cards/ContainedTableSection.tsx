import {
  Button,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
  cn,
} from '@md/ui'
import { Plus } from 'lucide-react'
import { ReactNode, useState } from 'react'

import {
  TableFooterSlotProvider,
  TableToolbarSlotProvider,
} from '@/components/table/TableToolbarSlot'
import { ADD_BUTTON } from '@/features/pricing/lines/editorStyles'

/**
 * A table in a bordered box on a detail page: the table's hairlines (0.5px at white 10.2%, drawn
 * for the list cards) are lost on this surface, so whole-pixel dividers in the frame's colour, and
 * a tinted header row. Harmless on a box that holds no table.
 */
export const containedTable = cn(
  '[&_thead_th]:!border-b [&_thead_th]:!border-border [&_thead_th]:bg-foreground/[0.035]',
  '[&_tbody_tr:not(:last-child)>td]:!border-b [&_td]:!border-border [&_tbody_td]:!border-t-0'
)

/**
 * A contained table's rows, as Settings and the customer page lay them out: 24px in on either
 * side, 32px column headers in 13px muted, 52px rows of 13px text. With `containedTable` in a
 * bordered box (see `ContainedTableSection`).
 */
export const compactTable =
  '[&_td:first-child]:pl-6 [&_td:last-child]:pr-6 [&_td]:px-2.5 [&_th:first-child]:pl-6 [&_th:last-child]:pr-6 [&_th]:!h-8 [&_th]:px-2.5 [&_th]:text-[13px] [&_th]:font-medium [&_th]:text-foreground/60 [&_tbody_tr]:h-[52px] [&_td]:text-[13px]'

/**
 * A table that draws its own bordered frame (GrantsTable, the licenses table) set as a contained,
 * compact table: the frame on the card fill, the tinted header row (in place of the table's own
 * header fill and top rule), the rows above, their cells centred vertically.
 */
export const containedFramedTable = cn(
  containedTable,
  compactTable,
  '[&_thead]:!border-t-0 [&_thead]:!bg-transparent [&_div.rounded-lg]:bg-contained [&_td]:!align-middle'
)

/** A section's "New …" action: a quiet outlined icon button, named by its tooltip. */
export const SectionAddButton = ({ label, onClick }: { label: string; onClick: () => void }) => (
  <Tooltip>
    <TooltipTrigger asChild>
      <Button
        variant="ghost"
        size="sm"
        // A circle: a translucent outline over a fill a step lighter than the surface.
        className="size-7 rounded-full border border-foreground/10 bg-foreground/[0.04] px-0 text-muted-foreground hover:bg-foreground/[0.08] hover:text-foreground"
        onClick={onClick}
        aria-label={label}
      >
        <Plus size={14} />
      </Button>
    </TooltipTrigger>
    <TooltipContent>{label}</TooltipContent>
  </Tooltip>
)

/**
 * A table in its frame as the customer page's Invoices: `ContainedTableSection`'s bordered box and
 * `containedTable`, the rows as the list table (CustomTable) sets them: separated cells with a
 * rule under each, 32px headers in 13px muted, 52px rows of 13px text, 16px in on either side,
 * the cells centred, a light tint on hover. For a table built by hand (`<Table>`) in that frame.
 * Its frame and rules in the translucent line colour (foreground at 12%, as the detail page's
 * frame), so they show on any surface: the quote editor's darker one as the customer page.
 */
export const FRAME_RULE = 'border-foreground/12'

export const framedTable = cn(
  'overflow-hidden rounded-lg border-[0.5px] bg-contained',
  FRAME_RULE,
  containedTable,
  // As specific as containedTable's own rules (thead th, tbody td), so the translucent colour wins.
  // Hairlines, as the frame: 0.5px.
  '[&_thead_th]:!border-b-[0.5px] [&_tbody_tr:not(:last-child)>td]:!border-b-[0.5px] [&_thead_th]:!border-foreground/12 [&_tbody_td]:!border-foreground/12',
  '[&_table]:border-separate [&_table]:border-spacing-0 [&_tr]:!border-b-0',
  '[&_thead]:!border-t-0 [&_thead]:!bg-transparent',
  '[&_tbody_tr]:h-[52px] [&_tbody_tr:hover]:bg-foreground/[0.04]',
  '[&_td]:px-2.5 [&_th]:px-2.5 [&_td:first-child]:pl-4 [&_th:first-child]:pl-4 [&_td:last-child]:pr-4 [&_th:last-child]:pr-4',
  // Every cell centred in its row, whatever sits in the others (a second line, a field).
  '[&_td]:!align-middle',
  '[&_th]:!h-8 [&_th]:font-medium [&_th]:text-[13px] [&_th]:text-foreground/60 [&_td]:text-[13px]'
)

/**
 * A list of rows in the tables' frame: the same translucent rules, 16px in per row. The rows draw
 * the rule under them, so a `FrameFooter` at the end drops its own.
 */
export const framedList = cn(
  'divide-y divide-foreground/12 overflow-hidden rounded-lg border border-foreground/12 bg-contained',
  '[&>[data-frame-footer]]:border-t-0'
)

/** A frame's empty state: a line of centred text in the box. */
export const FrameEmpty = ({ children }: { children: ReactNode }) => (
  <p className="px-4 py-6 text-center text-[13px] text-muted-foreground">{children}</p>
)

/**
 * The band under a table's rows, inside its frame: what can be added to it (`AddMenuButton`s).
 * 16px in, as the frame's first column.
 */
export const FrameFooter = ({
  className,
  children,
}: {
  className?: string
  children: ReactNode
}) => (
  <div
    data-frame-footer
    className={cn(
      'flex flex-wrap items-center gap-2 border-t-[0.5px] border-foreground/12 px-4 py-3',
      className
    )}
  >
    {children}
  </div>
)

/**
 * An add action in a frame's footer: a small secondary button named by what it adds, its menu
 * (the app's searchable Command) in a Popover under it.
 */
export const AddMenuButton = ({
  label,
  open,
  onOpenChange,
  disabled,
  title,
  align = 'start',
  contentClassName,
  className,
  children,
}: {
  label: string
  open: boolean
  onOpenChange: (open: boolean) => void
  disabled?: boolean
  /** Why it is disabled. */
  title?: string
  align?: 'start' | 'end'
  contentClassName?: string
  /** The trigger's own look, e.g. the hairline frame of the pricing's timeline. */
  className?: string
  children: ReactNode
}) => (
  <Popover open={open} onOpenChange={onOpenChange}>
    <PopoverTrigger asChild>
      <Button
        type="button"
        variant="secondary"
        size="sm"
        hasIcon
        disabled={disabled}
        title={title}
        className={cn(ADD_BUTTON, className)}
      >
        <Plus size={14} />
        {label}
      </Button>
    </PopoverTrigger>
    <PopoverContent align={align} className={cn('w-80 p-0', contentClassName)}>
      {children}
    </PopoverContent>
  </Popover>
)

/**
 * A titled table on the customer page, framed as the tables in Settings: a heading with the
 * table's paging, its view options and an optional "New …" action, then the rows in a bordered
 * box, with no footer.
 */
export const ContainedTableSection = ({
  title,
  actionLabel,
  onAction,
  headerExtra,
  children,
}: {
  title: string
  /** "New invoice", "New quote"…: the add button's tooltip. Left out without `onAction`. */
  actionLabel?: string
  onAction?: () => void
  /** More controls in the heading, before the paging (e.g. a period picker). */
  headerExtra?: ReactNode
  children: ReactNode
}) => {
  const [toolbarSlot, setToolbarSlot] = useState<HTMLDivElement | null>(null)
  const [pagingSlot, setPagingSlot] = useState<HTMLDivElement | null>(null)

  return (
    <section className="flex flex-col gap-4">
      <div className="flex h-7 items-center justify-between gap-2">
        <h3 className="text-base font-medium">{title}</h3>
        <div className="flex items-center gap-2">
          {headerExtra}
          {/* The table's pagination portals in here, as into a list card's footer. On a single
              page it is only a count ("4 results"), which the heading leaves out. */}
          <div ref={setPagingSlot} className="flex items-center [&>span]:hidden" />
          <div ref={setToolbarSlot} className="flex items-center" />
          {onAction && actionLabel && <SectionAddButton label={actionLabel} onClick={onAction} />}
        </div>
      </div>
      <div
        className={cn(
          'overflow-hidden rounded-lg border border-border bg-contained',
          containedTable
        )}
      >
        <TableToolbarSlotProvider value={toolbarSlot}>
          <TableFooterSlotProvider value={pagingSlot}>{children}</TableFooterSlotProvider>
        </TableToolbarSlotProvider>
      </div>
    </section>
  )
}
