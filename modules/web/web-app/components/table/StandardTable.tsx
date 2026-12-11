import { TableCell, TableRow, cn } from '@md/ui'
import {
  ColumnDef,
  OnChangeFn,
  VisibilityState,
  PaginationState,
  Row,
  SortingState,
  flexRender,
} from '@tanstack/react-table'
import { Fragment, ReactNode, useRef, useState } from 'react'
import { Link } from 'react-router'

import { CustomTable } from '@/components/table/CustomTable'
import { GroupHeaderRow, SubGroupRow } from '@/components/table/GroupHeaderRow'
import { SELECT_COLUMN_ID, columnClassName } from '@/components/table/actionColumn'
import { useTableDensity, useTablePreferences } from '@/hooks/useTablePreferences'

interface StandardTableProps<A> {
  columns: ColumnDef<A>[]
  data: A[] | undefined
  sortable?: boolean
  sorting?: SortingState
  onSortingChange?: OnChangeFn<SortingState>
  pagination: PaginationState
  setPagination: OnChangeFn<PaginationState>
  totalCount: number
  /** The count stopped: at least `totalCount` rows match. */
  totalIsLowerBound?: boolean
  emptyMessage?: string | ReactNode
  isLoading?: boolean
  rowLink?: (row: Row<A>) => string
  /** Called when a row is hovered for a moment or focused, to prefetch what its link opens. */
  onRowIntent?: (row: Row<A>) => void
  rowClassName?: (row: Row<A>) => string
  // When set, enables per-user column visibility (persisted under this key) and
  // the discreet view-options menu. Omit to keep the plain table. Row height is
  // a separate global preference and applies regardless of this key.
  tableKey?: string
  defaultHidden?: string[]
  enableSelection?: boolean
  getRowId?: (originalRow: A, index: number) => string
  renderSelectionActions?: (rows: Row<A>[], clearSelection: () => void) => ReactNode
  /** Optional full-width metric strip above the rows, toggled from the view-options
   *  menu and remembered per table (needs `tableKey`). */
  chart?: ReactNode
  /** Externally controlled column visibility (e.g. an active saved view). Overrides the
   *  per-user preference while set; needs `tableKey`. */
  columnState?: ColumnState
  /** Inserts a full-width header row wherever the key changes between consecutive rows. */
  groupBy?: (row: A) => RowGroup
  /** Folds consecutive rows sharing a key into one row, closed until clicked. */
  subGroupBy?: (row: A) => RowGroup | undefined
}

/** A grouped row's first cell on the table's own inset, level with its group's header. */
const GROUPED_ROW = ''
/** A folded row's, level with its fold's name, past the chevron (24 + 14 + 8px). */
const SUB_GROUPED_ROW = '[&>td:first-child]:!pl-[46px]'

export interface RowGroup {
  key: string
  label: ReactNode
}

export interface ColumnState {
  visibility: VisibilityState
  onChange: OnChangeFn<VisibilityState>
  onReset: () => void
}

export const StandardTable = <A extends object>({
  columns,
  data,
  sortable,
  sorting,
  onSortingChange,
  pagination,
  setPagination,
  totalCount,
  totalIsLowerBound,
  emptyMessage = 'No data to display',
  isLoading,
  rowLink,
  onRowIntent,
  rowClassName,
  tableKey,
  defaultHidden,
  enableSelection,
  getRowId,
  renderSelectionActions,
  chart,
  columnState,
  groupBy,
  subGroupBy,
}: StandardTableProps<A>) => {
  const [openSubGroups, setOpenSubGroups] = useState<Set<string>>(new Set())
  const toggleSubGroup = (key: string) =>
    setOpenSubGroups(prev => {
      const next = new Set(prev)
      if (next.has(key)) next.delete(key)
      else next.add(key)
      return next
    })
  const enabled = !!tableKey
  const { columnVisibility, setColumnVisibility, showChart, setShowChart, reset } =
    useTablePreferences(tableKey ?? '', {
      defaultHidden,
    })
  const { density, setDensity } = useTableDensity()

  return (
    <CustomTable
      columns={columns}
      data={data}
      sortable={sortable}
      sorting={sorting}
      onSortingChange={onSortingChange}
      pagination={pagination}
      setPagination={setPagination}
      totalCount={totalCount}
      totalIsLowerBound={totalIsLowerBound}
      emptyMessage={emptyMessage}
      rowRenderer={(row, index, rows) => {
        const sub = subGroupBy?.(row.original)
        const rendered = standardRowRenderer(
          row,
          rowLink,
          sub
            ? r => cn(SUB_GROUPED_ROW, rowClassName?.(r))
            : groupBy
              ? r => cn(GROUPED_ROW, rowClassName?.(r))
              : rowClassName,
          onRowIntent
        )
        const colSpan = row.getVisibleCells().length
        const group = groupBy?.(row.original)
        const startsGroup =
          !!group && (index === 0 || groupBy?.(rows[index - 1].original).key !== group.key)
        const startsSub =
          !!sub &&
          (startsGroup || index === 0 || subGroupBy?.(rows[index - 1].original)?.key !== sub.key)
        if (!startsGroup && !startsSub) return sub && !openSubGroups.has(sub.key) ? null : rendered
        return (
          <Fragment key={row.id}>
            {startsGroup && <GroupHeaderRow colSpan={colSpan}>{group.label}</GroupHeaderRow>}
            {sub && startsSub && (
              <SubGroupRow
                colSpan={colSpan}
                open={openSubGroups.has(sub.key)}
                onToggle={() => toggleSubGroup(sub.key)}
              >
                {sub.label}
              </SubGroupRow>
            )}
            {(!sub || openSubGroups.has(sub.key)) && rendered}
          </Fragment>
        )
      }}
      isLoading={isLoading}
      columnVisibility={enabled ? (columnState?.visibility ?? columnVisibility) : undefined}
      onColumnVisibilityChange={
        enabled ? (columnState?.onChange ?? setColumnVisibility) : undefined
      }
      density={density}
      onDensityChange={setDensity}
      showViewOptions={enabled}
      onResetPreferences={
        columnState
          ? () => {
              columnState.onReset()
              setShowChart(true)
            }
          : reset
      }
      enableSelection={enableSelection}
      getRowId={getRowId}
      renderSelectionActions={renderSelectionActions}
      chart={chart}
      showChart={showChart}
      onShowChartChange={setShowChart}
    />
  )
}

// Names the row for its cells: a control can show on the row's hover (`group-hover/row:`), as the
// API handle's copy button does on the plans list.
const ROW_GROUP = 'group/row'

const standardRowRenderer = <A extends object>(
  row: Row<A>,
  rowLink?: (row: Row<A>) => string,
  rowClassName?: (row: Row<A>) => string,
  onRowIntent?: (row: Row<A>) => void
) => {
  const visibleCells = row.getVisibleCells()
  // The row's primary item: the first column after the selection checkbox. Its label underlines
  // on hover when the row leads somewhere (see `mt-row-primary` in main.css).
  const primaryCellId = visibleCells.find(cell => cell.column.id !== SELECT_COLUMN_ID)?.id

  const cells = visibleCells.map(cell => {
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const colDef = cell.column.columnDef as any
    const skipLink = colDef.meta?.skipLink === true
    const isPrimary = cell.id === primaryCellId
    const content = flexRender(cell.column.columnDef.cell, cell.getContext())
    return (
      <TableCell
        key={cell.id}
        className={columnClassName(colDef)}
        data-primary={isPrimary || undefined}
      >
        {rowLink && !skipLink ? (
          <Link to={rowLink(row)} className="block w-full h-full align-middle min-h-[20px] min-w-1">
            {isPrimary ? <span className="mt-row-primary">{content}</span> : content}
          </Link>
        ) : (
          content
        )}
      </TableCell>
    )
  })

  // Selected rows get a light tint (see the row styles in CustomTable).
  const selected = row.getIsSelected() ? 'selected' : undefined

  if (onRowIntent) {
    return (
      <IntentRow
        key={row.id}
        className={cn(ROW_GROUP, rowClassName?.(row))}
        data-state={selected}
        data-row-id={row.id}
        onIntent={() => onRowIntent(row)}
      >
        {cells}
      </IntentRow>
    )
  }

  return (
    <TableRow
      key={row.id}
      className={cn(ROW_GROUP, rowClassName?.(row))}
      data-state={selected}
      data-row-id={row.id}
    >
      {cells}
    </TableRow>
  )
}

// Long enough to skip rows the pointer only sweeps across.
const HOVER_INTENT_MS = 80

const IntentRow = ({
  className,
  onIntent,
  children,
  'data-state': dataState,
  'data-row-id': rowId,
}: {
  className?: string
  onIntent: () => void
  children: ReactNode
  'data-state'?: string
  'data-row-id'?: string
}) => {
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined)
  const cancel = () => clearTimeout(timer.current)

  return (
    <TableRow
      className={className}
      data-state={dataState}
      data-row-id={rowId}
      onPointerEnter={() => {
        cancel()
        timer.current = setTimeout(onIntent, HOVER_INTENT_MS)
      }}
      onPointerLeave={cancel}
      onPointerDown={onIntent}
      onFocus={onIntent}
    >
      {children}
    </TableRow>
  )
}
