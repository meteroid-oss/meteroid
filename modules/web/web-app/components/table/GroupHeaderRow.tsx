import { TableCell, TableRow, cn } from '@md/ui'
import { ChevronDown, ChevronRight } from 'lucide-react'

import type { ReactNode } from 'react'

const HEADER = 'bg-muted/40 py-1.5 text-xs font-medium text-muted-foreground'

export const GroupHeaderRow = ({ colSpan, children }: { colSpan: number; children: ReactNode }) => (
  // `[&&]` outranks the table's row and cell rules (height, padding, text) in every density.
  <TableRow className="[&&]:!h-9 [&&]:bg-foreground/[0.07] [&&]:hover:!bg-foreground/[0.07]">
    <TableCell
      colSpan={colSpan}
      className="[&&]:!py-0 [&&]:text-[13px] [&&]:font-semibold [&&]:text-foreground"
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
    <TableCell colSpan={colSpan} className="[&&]:!py-0 [&&]:!pl-10">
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
