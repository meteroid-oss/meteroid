import { Popover, PopoverContent, PopoverTrigger } from '@md/ui'
import { ColumnDef, OnChangeFn, PaginationState, SortingState } from '@tanstack/react-table'
import { MoreVerticalIcon } from 'lucide-react'
import { useMemo } from 'react'
import { Link } from 'react-router'

import { ColumnState, StandardTable } from '@/components/table/StandardTable'
import { CreditNoteStatusBadge } from '@/features/creditNotes/CreditNoteStatusBadge'
import {
  ACTIONS_COLUMN_ID,
  useCustomPropertyColumns,
  withCustomPropertyColumns,
} from '@/features/customproperties/useCustomPropertyColumns'
import { useBasePath } from '@/hooks/useBasePath'
import { formatCurrency } from '@/lib/utils/numbers'
import { CreditNote } from '@/rpc/api/creditnotes/v1/models_pb'
import { CustomPropertyEntityType } from '@/rpc/api/customproperties/v1/models_pb'
import { parseAndFormatDate } from '@/utils/date'

interface CreditNotesTableProps {
  data: CreditNote[]
  pagination: PaginationState
  setPagination: OnChangeFn<PaginationState>
  totalCount: number
  totalIsLowerBound?: boolean
  isLoading?: boolean
  sorting?: SortingState
  onSortingChange?: OnChangeFn<SortingState>
  /** Column visibility controlled by an active saved view. */
  columnState?: ColumnState
}

export const CreditNotesTable = ({
  data,
  pagination,
  setPagination,
  totalCount,
  totalIsLowerBound,
  isLoading,
  sorting,
  onSortingChange,
  columnState,
}: CreditNotesTableProps) => {
  const basePath = useBasePath()

  const { columns: customPropertyColumns, hiddenIds: customPropertyHiddenIds } =
    useCustomPropertyColumns<CreditNote>(CustomPropertyEntityType.CREDIT_NOTE)

  const baseColumns = useMemo<ColumnDef<CreditNote>[]>(
    () => [
      {
        id: 'credit_note_number',
        header: 'Credit Note #',
        accessorKey: 'creditNoteNumber',
      },
      {
        id: 'customer_name',
        header: 'Customer',
        accessorKey: 'customerName',
      },
      {
        id: 'amount',
        header: 'Amount',
        accessorFn: cell => formatCurrency(Math.abs(Number(cell.total)), cell.currency),
      },
      {
        header: 'Currency',
        accessorKey: 'currency',
        enableSorting: false,
      },
      {
        id: 'created_at',
        header: 'Created',
        accessorFn: cell => parseAndFormatDate(cell.createdAt),
      },
      {
        id: 'status',
        header: 'Status',
        enableSorting: true,
        cell: ({ row }) => <CreditNoteStatusBadge status={row.original.status} />,
      },
      {
        id: ACTIONS_COLUMN_ID,
        accessorKey: 'id',
        header: '',
        className: 'w-2',
        enableSorting: false,
        cell: ({ row }) => (
          <Popover>
            <PopoverTrigger>
              <MoreVerticalIcon size={16} className="cursor-pointer text-faint-foreground hover:text-foreground transition-colors" />
            </PopoverTrigger>
            <PopoverContent className="p-0 pl-4 text-sm w-36 " side="bottom" align="end">
              <Link
                className="flex items-center h-10 w-full "
                to={`${basePath}/invoices/credit-notes/${row.original.id}`}
              >
                View credit note
              </Link>
            </PopoverContent>
          </Popover>
        ),
      },
    ],
    [basePath]
  )

  const columns = useMemo(
    () => withCustomPropertyColumns(baseColumns, customPropertyColumns),
    [baseColumns, customPropertyColumns]
  )

  return (
    <StandardTable
      tableKey="credit_notes"
      columnState={columnState}
      columns={columns}
      data={data}
      sortable={true}
      sorting={sorting}
      onSortingChange={onSortingChange}
      pagination={pagination}
      setPagination={setPagination}
      totalCount={totalCount}
      totalIsLowerBound={totalIsLowerBound}
      isLoading={isLoading}
      defaultHidden={customPropertyHiddenIds}
      rowLink={row => `${basePath}/invoices/credit-notes/${row.original.id}`}
    />
  )
}
