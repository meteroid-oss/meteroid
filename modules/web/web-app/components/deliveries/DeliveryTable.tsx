import { Skeleton, Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@md/ui'
import { type OnChangeFn, type PaginationState } from '@tanstack/react-table'
import { type ReactNode } from 'react'

import Pagination from '@/components/table/CustomTable/components/Pagination/Pagination'
import { framedTable } from '@/features/customers/cards/ContainedTableSection'
import { parseAndFormatDateTime } from '@/utils/date'

export interface DeliveryRow {
  id: string
  /** What was sent: an event type, a notice's title. */
  title: ReactNode
  /** A short mark beside it, e.g. `test` or `manual`. */
  tag?: string
  status: ReactNode
  attempts: number
  /** The destination's answer, or why it failed. */
  response?: ReactNode
  createdAt: string
}

/**
 * Sends to one destination, newest first: a webhook endpoint's events or a notification
 * channel's notices, so both read alike. A row opens its detail when `onOpen` is given. The rows
 * in the tables' one frame; with none, the empty line (and `emptyAction`) under the section's
 * title, unframed.
 */
export const DeliveryTable = ({
  rows,
  isLoading,
  emptyText = 'No deliveries yet.',
  emptyAction,
  titleHeader = 'Event',
  responseHeader = 'Response',
  onOpen,
  pagination,
  setPagination,
  totalCount,
  totalIsLowerBound,
}: {
  rows: DeliveryRow[]
  isLoading: boolean
  emptyText?: string
  /** One thing to do about it, e.g. send a test. */
  emptyAction?: ReactNode
  titleHeader?: string
  responseHeader?: string
  onOpen?: (id: string) => void
  pagination: PaginationState
  setPagination: OnChangeFn<PaginationState>
  totalCount: number
  totalIsLowerBound?: boolean
}) => (
  <>
    {!isLoading && rows.length === 0 ? (
      <div className="flex flex-col items-center gap-3 py-10 text-center text-[13px] text-muted-foreground">
        {emptyText}
        {emptyAction}
      </div>
    ) : (
      <div className={framedTable}>
        {isLoading ? (
          <div className="space-y-2 p-4">
            <Skeleton height={20} width="100%" />
            <Skeleton height={20} width="100%" />
          </div>
        ) : (
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>{titleHeader}</TableHead>
                <TableHead className="w-px whitespace-nowrap">Status</TableHead>
                <TableHead className="w-px whitespace-nowrap">Attempts</TableHead>
                <TableHead className="w-px whitespace-nowrap">{responseHeader}</TableHead>
                <TableHead className="w-px whitespace-nowrap">Created</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {rows.map(row => (
                <TableRow
                  key={row.id}
                  className={onOpen ? 'cursor-pointer' : undefined}
                  onClick={onOpen ? () => onOpen(row.id) : undefined}
                >
                  <TableCell className="max-w-[260px] truncate font-mono text-xs">
                    {row.title}
                    {row.tag && (
                      <span className="ml-1.5 text-[10.5px] uppercase tracking-wide text-muted-foreground">
                        {row.tag}
                      </span>
                    )}
                  </TableCell>
                  <TableCell className="w-px">{row.status}</TableCell>
                  <TableCell className="w-px text-center text-sm text-muted-foreground">
                    {row.attempts}
                  </TableCell>
                  <TableCell className="w-px max-w-[260px] truncate text-center text-sm text-muted-foreground">
                    {row.response ?? '—'}
                  </TableCell>
                  <TableCell className="w-px whitespace-nowrap text-sm text-muted-foreground">
                    {parseAndFormatDateTime(row.createdAt)}
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        )}
      </div>
    )}

    <Pagination
      pagination={pagination}
      setPagination={setPagination}
      totalCount={totalCount}
      totalIsLowerBound={totalIsLowerBound}
      isLoading={isLoading}
    />
  </>
)
