import {
  Badge,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@md/ui'
import { ColumnDef, OnChangeFn, PaginationState, Row, SortingState } from '@tanstack/react-table'
import { format, parseISO } from 'date-fns'
import { CopyIcon, Eye, MoreVerticalIcon, UserIcon } from 'lucide-react'
import { ReactNode, useMemo } from 'react'
import { useNavigate } from 'react-router'
import { toast } from 'sonner'

import { ColumnState, StandardTable } from '@/components/table/StandardTable'
import { CustomerAvatar } from '@/features/customers/CustomerAvatar'
import {
  useCustomPropertyColumns,
  withCustomPropertyColumns,
} from '@/features/customproperties/useCustomPropertyColumns'
import { ROW_MENU } from '@/features/pricing/lines/editorStyles'
import { useResourceChips } from '@/features/resources/hooks'
import { SubscriptionStatusBadge } from '@/features/subscriptions/SubscriptionStatusBadge'
import { TrialStatusBadge } from '@/features/subscriptions/trial/TrialStatusBadge'
import { onFileLabel, trialPaymentMethod } from '@/features/subscriptions/trial/trialList'
import { formatShortDay } from '@/features/subscriptions/utils/dates'
import { useBasePath } from '@/hooks/useBasePath'
import { usePrefetch } from '@/hooks/usePrefetch'
import { mapDateFromGrpcv2 } from '@/lib/mapping'
import { formatCurrency } from '@/lib/utils/numbers'
import { CustomPropertyEntityType } from '@/rpc/api/customproperties/v1/models_pb'
import { ContractLock, SoldVia, Subscription } from '@/rpc/api/subscriptions/v1/models_pb'
import { getSubscriptionDetails } from '@/rpc/api/subscriptions/v1/subscriptions-SubscriptionsService_connectquery'

import type { FunctionComponent } from 'react'

interface SubscriptionsTableProps {
  data: Subscription[]
  tableKey?: string
  pagination: PaginationState
  setPagination: OnChangeFn<PaginationState>
  totalCount: number
  totalIsLowerBound?: boolean
  isLoading?: boolean
  hideCustomer?: boolean
  hidePlan?: boolean
  sorting?: SortingState
  onSortingChange?: OnChangeFn<SortingState>
  chart?: ReactNode
  /** Column visibility controlled by an active saved view. */
  columnState?: ColumnState
  /** The trial's end, payment method and status, from each row's trial summary. */
  trialColumns?: boolean
  /** When filters leave no row. */
  emptyMessage?: ReactNode
}

// "Mar 2, 2026": the lists' one date format.
const DAY = 'MMM d, yyyy'

/** An empty cell: a muted em dash, never "N/A", "-" or blank. */
const EMPTY = <span className="text-muted-foreground">—</span>

// Numbers and dates: right-aligned, tabular.
const RIGHT = 'text-right tabular-nums [&>div]:justify-end'

/** A row's ⋮: where to go from it, and its id to copy. No action changes the subscription. */
const SubscriptionRowMenu = ({ subscription }: { subscription: Subscription }) => {
  const basePath = useBasePath()
  const navigate = useNavigate()
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button
          type="button"
          aria-label="Subscription options"
          className={ROW_MENU}
          onClick={e => e.stopPropagation()}
        >
          <MoreVerticalIcon size={14} />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" onClick={e => e.stopPropagation()}>
        <DropdownMenuItem onSelect={() => navigate(`${basePath}/subscriptions/${subscription.id}`)}>
          <Eye size={16} className="mr-2" />
          View subscription
        </DropdownMenuItem>
        <DropdownMenuItem
          onSelect={() => navigate(`${basePath}/customers/${subscription.customerId}`)}
        >
          <UserIcon size={16} className="mr-2" />
          View customer
        </DropdownMenuItem>
        <DropdownMenuItem
          onSelect={() =>
            void navigator.clipboard
              .writeText(subscription.id)
              .then(() => toast.success('Subscription ID copied'))
          }
        >
          <CopyIcon size={16} className="mr-2" />
          Copy ID
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

const lockLabel: Record<ContractLock, string> = {
  [ContractLock.NONE]: 'Term',
  [ContractLock.AT_TERM_END]: 'Locked',
  [ContractLock.WITH_FEE]: 'Fee',
}

const soldViaLabel: Record<SoldVia, string> = {
  [SoldVia.SELF_SERVE]: 'Self-serve',
  [SoldVia.QUOTE]: 'Quote',
  [SoldVia.APP]: 'App',
  [SoldVia.API]: 'API',
  [SoldVia.IMPORT]: 'Import',
}

/** Hidden until picked from the view menu. */
const CONTRACT_HIDDEN = ['contract', 'sold_via']

const trialPaymentMethodCell = (subscription: Subscription) => {
  switch (trialPaymentMethod(subscription)) {
    case 'invoice':
      return 'Invoice'
    case 'on_file':
      return onFileLabel(subscription)
    case 'none':
      return (
        <Badge variant="warning" size="sm">
          None
        </Badge>
      )
    default:
      return EMPTY
  }
}

const TRIAL_COLUMNS: ColumnDef<Subscription>[] = [
  {
    id: 'trial_ends_on',
    header: 'Trial ends',
    enableSorting: false,
    cell: ({ row }: { row: Row<Subscription> }) =>
      row.original.trial ? formatShortDay(row.original.trial.endsOn) : EMPTY,
  },
  {
    id: 'trial_payment_method',
    header: 'Payment method',
    enableSorting: false,
    cell: ({ row }: { row: Row<Subscription> }) => trialPaymentMethodCell(row.original),
  },
  {
    id: 'trial_status',
    header: 'Trial',
    enableSorting: false,
    cell: ({ row }: { row: Row<Subscription> }) =>
      row.original.trial ? <TrialStatusBadge status={row.original.trial.status} /> : EMPTY,
  },
]

export const SubscriptionsTable: FunctionComponent<SubscriptionsTableProps> = ({
  data,
  tableKey,
  pagination,
  setPagination,
  totalCount,
  totalIsLowerBound,
  isLoading,
  hideCustomer = false,
  hidePlan = false,
  sorting,
  onSortingChange,
  chart,
  columnState,
  trialColumns = false,
  emptyMessage,
}) => {
  const basePath = useBasePath()
  const prefetch = usePrefetch()
  const chips = useResourceChips()

  const { columns: customPropertyColumns, hiddenIds: customPropertyHiddenIds } =
    useCustomPropertyColumns<Subscription>(CustomPropertyEntityType.SUBSCRIPTION)

  const hasContract = data.some(subscription => subscription.contract)

  // Identity (the customer), relations (the plan), status, facts, amounts, dates, then the row
  // menu: numbers and dates right-aligned, one line per cell, "—" when empty.
  const baseColumns = useMemo<ColumnDef<Subscription>[]>(
    () =>
      [
        {
          id: 'customer_name',
          header: 'Customer',
          accessorKey: 'customerName',
          cell: ({ row }: { row: Row<Subscription> }) => (
            <span className="flex min-w-0 items-center gap-2">
              <CustomerAvatar name={row.original.customerName} size="xs" />
              <span className="truncate font-medium text-foreground">
                {row.original.customerName}
              </span>
            </span>
          ),
        },
        {
          id: 'plan_name',
          header: 'Plan',
          accessorKey: 'planName',
          cell: ({ row }: { row: Row<Subscription> }) => (
            <span className="flex min-w-0 items-center gap-2">
              <span className="truncate">{row.original.planName}</span>
              {row.original.resourceId && (
                <span className="shrink-0 truncate text-xs text-muted-foreground">
                  {chips.get(row.original.resourceId) ?? 'a resource'}
                </span>
              )}
            </span>
          ),
        },
        {
          id: 'status',
          header: 'Status',
          enableSorting: true,
          cell: ({ row }: { row: Row<Subscription> }) => (
            <SubscriptionStatusBadge status={row.original.status} pastDue={row.original.pastDue} />
          ),
        },
        {
          id: 'version',
          header: 'Version',
          accessorKey: 'version',
          enableSorting: false,
          cell: ({ row }: { row: Row<Subscription> }) =>
            row.original.version ? `v${row.original.version}` : EMPTY,
        },
        ...(trialColumns ? TRIAL_COLUMNS : []),
        ...(tableKey
          ? [
              {
                id: 'contract',
                header: 'Contract',
                enableSorting: false,
                cell: ({ row }: { row: Row<Subscription> }) =>
                  row.original.contract ? lockLabel[row.original.contract.lock] : EMPTY,
              },
              {
                id: 'sold_via',
                header: 'Sold via',
                enableSorting: false,
                cell: ({ row }: { row: Row<Subscription> }) =>
                  row.original.soldVia === undefined ? EMPTY : soldViaLabel[row.original.soldVia],
              },
            ]
          : []),
        {
          id: 'mrr_cents',
          header: 'MRR',
          className: RIGHT,
          // In the subscription's own currency, with its cents; none billed: "—".
          accessorFn: (cell: Subscription) => cell.mrrCents,
          cell: ({ row }: { row: Row<Subscription> }) =>
            row.original.mrrCents > 0
              ? formatCurrency(row.original.mrrCents, row.original.currency)
              : EMPTY,
        },
        {
          id: 'billing_start_date',
          header: 'Start date',
          className: RIGHT,
          accessorFn: (cell: Subscription) => cell.billingStartDate,
          cell: ({ row }: { row: Row<Subscription> }) =>
            row.original.billingStartDate
              ? format(mapDateFromGrpcv2(row.original.billingStartDate), DAY)
              : EMPTY,
        },
        {
          id: 'end_date',
          header: 'End date',
          className: RIGHT,
          enableSorting: true,
          cell: ({ row }: { row: Row<Subscription> }) =>
            row.original.endDate ? format(mapDateFromGrpcv2(row.original.endDate), DAY) : EMPTY,
        },
        ...(hasContract
          ? [
              {
                id: 'term_end',
                header: 'Term ends',
                className: RIGHT,
                enableSorting: false,
                cell: ({ row }: { row: Row<Subscription> }) =>
                  row.original.contract ? (
                    <span>
                      {format(parseISO(row.original.contract.termEnd), DAY)}
                      <span className="ml-1 text-xs text-muted-foreground">
                        {row.original.contract.autoRenew ? 'renews' : 'ends'}
                      </span>
                    </span>
                  ) : (
                    EMPTY
                  ),
              },
            ]
          : []),
        {
          id: 'actions',
          header: '',
          enableSorting: false,
          // Outside the row's link: the menu opens without leaving the list.
          meta: { skipLink: true },
          cell: ({ row }: { row: Row<Subscription> }) => (
            <SubscriptionRowMenu subscription={row.original} />
          ),
        },
      ]
        .filter(col => !hideCustomer || col.header !== 'Customer')
        .filter(col => !hidePlan || col.header !== 'Plan'),

    [hideCustomer, hidePlan, chips, trialColumns, hasContract, tableKey]
  )

  // Custom-property columns are opt-in via the view menu, which only exists when the table
  // has a `tableKey` (persisted visibility). Skip them on embedded, keyless lists.
  const columns = useMemo(
    () => (tableKey ? withCustomPropertyColumns(baseColumns, customPropertyColumns) : baseColumns),
    [baseColumns, customPropertyColumns, tableKey]
  )

  return (
    <StandardTable
      tableKey={tableKey}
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
      defaultHidden={tableKey ? [...customPropertyHiddenIds, ...CONTRACT_HIDDEN] : undefined}
      emptyMessage={emptyMessage}
      rowLink={row => `${basePath}/subscriptions/${row.original.id}`}
      onRowIntent={row => prefetch(getSubscriptionDetails, { subscriptionId: row.original.id })}
      chart={chart}
    />
  )
}
