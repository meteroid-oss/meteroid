import { TableCell, TableRow, cn } from '@md/ui'
import { ChevronDown, ChevronRight } from 'lucide-react'

import type { ReactNode } from 'react'

const HEADER = 'bg-muted/40 py-1.5 text-xs font-medium text-muted-foreground'

export const GroupHeaderRow = ({ colSpan, children }: { colSpan: number; children: ReactNode }) => (
  // `[&&]` outranks the table's row and cell rules (height, padding, text) in every density.
  // A quiet band over its rows: 32px, the title in the muted colour, the fill white at 4.2% on dark.
  // The fill on the cell, inside its border (`bg-clip-padding`): the hairline under the band then
  // lies on the table, as the one over it, not on the band, where it would read lighter.
  <TableRow className="[&&]:!h-8 [&&]:hover:!bg-transparent">
    <TableCell
      colSpan={colSpan}
      className="bg-clip-padding [&&]:!py-0 [&&]:text-xs [&&]:font-medium [&&]:text-muted-foreground [&&]:bg-foreground/[0.07] dark:[&&]:bg-white/[0.042]"
    >
      {children}
    </TableCell>
  </TableRow>
)

/** Consecutive rows folded into one, closed until clicked: "SQL limits · 7". */
export const SubGroupRow = ({
  colSpan,
  open,
  onToggle,
  children,
}: {
  colSpan: number
  open: boolean
  onToggle: () => void
  children: ReactNode
}) => (
  <TableRow className="[&&]:!h-9">
    <TableCell colSpan={colSpan} className="[&&]:!py-0">
      <button
        type="button"
        onClick={onToggle}
        aria-expanded={open}
        className="flex w-full items-center gap-2 text-left text-sm text-muted-foreground hover:text-foreground"
      >
        {open ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
        {children}
      </button>
    </TableCell>
  </TableRow>
)

/** The same header over a divided list that is not a table. */
export const GroupHeader = ({
  className,
  children,
}: {
  className?: string
  children: ReactNode
}) => <div className={cn(HEADER, className)}>{children}</div>
