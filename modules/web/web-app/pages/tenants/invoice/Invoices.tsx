import { Button } from '@md/ui'
import { useCallback, useState } from 'react'
import { Link, useSearchParams } from 'react-router'

import { Gate } from '@/components/Gate'
import { EmptyState } from '@/components/empty-state/EmptyState'
import { AddIcon } from '@/components/icons/AppIcons'
import { ListPageLayout, ListToolbarSearch, RefreshButton } from '@/components/layouts'
import { Slot, hasSlot } from '@/edition'
import { useCustomPropertyColumns } from '@/features/customproperties/useCustomPropertyColumns'
import { FilterBar, optionField } from '@/features/filters/FilterBar'
import { ContextChip } from '@/features/filters/FilterChip'
import { useEntityFilters } from '@/features/filters/useEntityFilters'
import { useRequestFilters } from '@/features/filters/useRequestFilters'
import { InvoicesTable } from '@/features/invoices'
import { INVOICES_DEFAULT_HIDDEN } from '@/features/invoices/InvoicesTable'
import { InvoicesTabs } from '@/features/invoices/InvoicesTabs'
import { ViewsBar } from '@/features/listviews/ViewsBar'
import { useSavedViews } from '@/features/listviews/useSavedViews'
import { useDebounceValue } from '@/hooks/useDebounce'
import { useIsExpressOrganization } from '@/hooks/useIsExpressOrganization'
import { enumSerde, useQueryState } from '@/hooks/useQueryState'
import { useListPagination, useResetPageOnChange } from '@/hooks/useTablePreferences'
import { useQuery } from '@/lib/connectrpc'
import { sortingStateToOrderBy } from '@/lib/utils/sorting'
import { CustomPropertyEntityType } from '@/rpc/api/customproperties/v1/models_pb'
import { listInvoices } from '@/rpc/api/invoices/v1/invoices-InvoicesService_connectquery'
import { InvoicePaymentStatus, InvoiceStatus } from '@/rpc/api/invoices/v1/models_pb'
import { EntityListType } from '@/rpc/api/listviews/v1/models_pb'

import type { SortingState } from '@tanstack/react-table'

const statusSerde = enumSerde(InvoiceStatus)
const textSerde = {
  serialize: (value: string | undefined) => value ?? '',
  deserialize: (value: string) => value || undefined,
}
const paymentStatusSerde = enumSerde(InvoicePaymentStatus)
const flagSerde = {
  serialize: (value: boolean) => (value ? 'true' : ''),
  deserialize: (value: string) => value === 'true' || value === '1',
}
const daysSerde = {
  serialize: (value: number | undefined) => (value === undefined ? '' : String(value)),
  deserialize: (value: string) => (/^\d+$/.test(value) ? Number(value) : undefined),
}
const OVERDUE_KEYS = ['overdue', 'overdue_min_days', 'overdue_max_days']

const overdueLabel = (minDays: number | undefined, maxDays: number | undefined) => {
  if (minDays !== undefined && maxDays !== undefined) return `${minDays}–${maxDays} days overdue`
  if (minDays !== undefined) return `${minDays}+ days overdue`
  if (maxDays !== undefined) return `Up to ${maxDays} days overdue`
  return 'Overdue'
}

const DEFAULT_SORTING: SortingState = [{ id: 'billing_period_start', desc: true }]
// URL params captured by saved views as quick filters.
const QUICK_KEYS = ['status', 'payment_status']

const STATUS_FIELD = optionField(
  'status',
  'Status',
  [
    { label: 'Draft', value: String(InvoiceStatus.DRAFT) },
    { label: 'Finalized', value: String(InvoiceStatus.FINALIZED) },
    { label: 'Uncollectible', value: String(InvoiceStatus.UNCOLLECTIBLE) },
    { label: 'Void', value: String(InvoiceStatus.VOID) },
    { label: 'Closed', value: String(InvoiceStatus.CLOSED) },
  ],
  { multi: false }
)

const PAYMENT_FIELD = optionField(
  'payment_status',
  'Payment',
  [
    { label: 'Unpaid', value: String(InvoicePaymentStatus.UNPAID) },
    { label: 'Processing', value: String(InvoicePaymentStatus.PROCESSING) },
    { label: 'Partially paid', value: String(InvoicePaymentStatus.PARTIALLY_PAID) },
    { label: 'Paid', value: String(InvoicePaymentStatus.PAID) },
    { label: 'Payment failed', value: String(InvoicePaymentStatus.ERRORED) },
    { label: 'Carried forward', value: String(InvoicePaymentStatus.CARRIED) },
  ],
  { multi: false }
)

export const Invoices = () => {
  const isExpress = useIsExpressOrganization()
  const [text, setText] = useState('')
  const [status, setStatus] = useQueryState<InvoiceStatus | undefined>(
    'status',
    undefined,
    statusSerde
  )
  const [paymentStatus, setPaymentStatus] = useQueryState<InvoicePaymentStatus | undefined>(
    'payment_status',
    undefined,
    paymentStatusSerde
  )
  // Set by a subscription's "All invoices" link.
  const [subscription, setSubscription] = useQueryState<string | undefined>(
    'subscription',
    undefined,
    textSerde
  )
  // Set by a subscription's Outstanding amount, and with its age by Home.
  const [overdue] = useQueryState<boolean>('overdue', false, flagSerde)
  const [overdueMinDays] = useQueryState<number | undefined>(
    'overdue_min_days',
    undefined,
    daysSerde
  )
  const [overdueMaxDays] = useQueryState<number | undefined>(
    'overdue_max_days',
    undefined,
    daysSerde
  )
  const [, setSearchParams] = useSearchParams()
  // One update: setters called in a row would each start from the same params.
  const clearOverdue = () =>
    setSearchParams(prev => {
      const next = new URLSearchParams(prev)
      OVERDUE_KEYS.forEach(key => next.delete(key))
      return next
    })
  // Set by Home.
  const [blocked, setBlocked] = useQueryState<boolean>('blocked', false, flagSerde)
  const [inRecovery, setInRecovery] = useQueryState<boolean>('in_recovery', false, flagSerde)
  const [sorting, setSorting] = useState<SortingState>(DEFAULT_SORTING)

  const debouncedText = useDebounceValue(text, 400)

  const [pagination, setPagination] = useListPagination()

  const [filters, setFilters] = useEntityFilters()
  const requestFilters = useRequestFilters(CustomPropertyEntityType.INVOICE, filters)
  const { hiddenIds: cpHiddenIds } = useCustomPropertyColumns(CustomPropertyEntityType.INVOICE)
  const savedViews = useSavedViews({
    listType: EntityListType.INVOICE,
    quickKeys: QUICK_KEYS,
    filters,
    sorting,
    setSorting,
    defaultSorting: DEFAULT_SORTING,
    tableKey: 'invoices',
    defaultHidden: [...INVOICES_DEFAULT_HIDDEN, ...cpHiddenIds],
  })
  const queryEnabled = savedViews.ready && requestFilters.ready

  useResetPageOnChange(setPagination, [
    debouncedText,
    status,
    paymentStatus,
    subscription,
    overdue,
    overdueMinDays,
    overdueMaxDays,
    blocked,
    inRecovery,
    filters,
  ])

  const handleSortingChange = useCallback(
    (updaterOrValue: SortingState | ((old: SortingState) => SortingState)) => {
      setSorting(prev =>
        typeof updaterOrValue === 'function' ? updaterOrValue(prev) : updaterOrValue
      )
      setPagination(prev => ({ ...prev, pageIndex: 0 }))
    },
    [setPagination]
  )

  const invoicesQuery = useQuery(
    listInvoices,
    {
      orderBy: sortingStateToOrderBy(sorting),
      search: debouncedText || '',
      status,
      paymentStatus,
      subscriptionId: subscription,
      overdue: overdue || undefined,
      overdueMinDays: overdue ? overdueMinDays : undefined,
      overdueMaxDays: overdue ? overdueMaxDays : undefined,
      blocked: blocked || undefined,
      inRecovery: inRecovery || undefined,
      filters: requestFilters.protoFilters,
      pagination: {
        perPage: pagination.pageSize,
        page: pagination.pageIndex,
      },
    },
    { enabled: queryEnabled }
  )

  const data = invoicesQuery.data?.invoices ?? []
  const count = invoicesQuery.data?.paginationMeta?.totalItems ?? 0
  const isLoading = invoicesQuery.isLoading || !queryEnabled
  // No invoice at all gets the empty state; anything that narrows the list (search, a filter, a
  // view, a subscription's or overdue context) keeps the table, so the filters stay reachable.
  const isNarrowed =
    !!debouncedText ||
    status !== undefined ||
    paymentStatus !== undefined ||
    !!subscription ||
    overdue ||
    blocked ||
    inRecovery ||
    filters.length > 0 ||
    !!savedViews.activeView
  const isEmpty =
    !isNarrowed && pagination.pageIndex === 0 && invoicesQuery.isSuccess && count === 0

  return (
    <ListPageLayout
      title="Invoices"
      tabs={<InvoicesTabs />}
      actions={
        isExpress ? undefined : (
          <>
            <Button variant="outline" disabled size="sm">
              Import / Export
            </Button>
            <Gate perm="billing:invoices:manage">
              <Button asChild variant="primary" size="sm" hasIcon>
                <Link to="create">
                  <AddIcon /> New invoice
                </Link>
              </Button>
            </Gate>
          </>
        )
      }
      footer={<ViewsBar views={savedViews} entityLabel="invoices" />}
      toolbar={
        <>
          <ListToolbarSearch value={text} onChange={setText} placeholder="Search invoices" />
          <FilterBar
            entityType={CustomPropertyEntityType.INVOICE}
            filters={filters}
            onChange={setFilters}
            local={[
              {
                field: STATUS_FIELD,
                values: status !== undefined ? [String(status)] : [],
                set: ([value]) => setStatus(value ? (Number(value) as InvoiceStatus) : undefined),
              },
              {
                field: PAYMENT_FIELD,
                values: paymentStatus !== undefined ? [String(paymentStatus)] : [],
                set: ([value]) =>
                  setPaymentStatus(value ? (Number(value) as InvoicePaymentStatus) : undefined),
              },
            ]}
            entityGroup="Properties"
          />
          {subscription && (
            <ContextChip
              label="Subscription"
              value={subscription}
              onRemove={() => setSubscription(undefined)}
              removeLabel="Show invoices of every subscription"
            />
          )}
          {overdue && (
            <ContextChip
              label={overdueLabel(overdueMinDays, overdueMaxDays)}
              onRemove={clearOverdue}
              removeLabel="Show invoices whether overdue or not"
            />
          )}
          {blocked && (
            <ContextChip
              label="Can't be issued"
              onRemove={() => setBlocked(false)}
              removeLabel="Show invoices whether they can be issued or not"
            />
          )}
          {inRecovery && (
            <ContextChip
              label="Payment retrying"
              onRemove={() => setInRecovery(false)}
              removeLabel="Show invoices whether a payment is retrying or not"
            />
          )}
        </>
      }
      toolbarTrailing={
        <RefreshButton isLoading={isLoading} onClick={() => invoicesQuery.refetch()} />
      }
    >
      {isEmpty ? (
        <EmptyState
          title="No invoices yet"
          description="Invoices show up here once a subscription bills, first as drafts and then finalized."
          scene="invoices"
          actions={
            isExpress ? undefined : (
              <Gate perm="billing:invoices:manage">
                <Button size="sm" variant="default" asChild>
                  <Link to="create">New invoice</Link>
                </Button>
              </Gate>
            )
          }
        />
      ) : (
        <InvoicesTable
          tableKey="invoices"
          data={data}
          totalCount={count}
          totalIsLowerBound={invoicesQuery.data?.paginationMeta?.totalIsLowerBound}
          pagination={pagination}
          setPagination={setPagination}
          isLoading={isLoading}
          sorting={sorting}
          onSortingChange={handleSortingChange}
          chart={
            hasSlot('listPage.metricStrip') ? (
              <Slot name="listPage.metricStrip" metricKey="outstanding_ar" />
            ) : undefined
          }
          columnState={savedViews.columnState}
        />
      )}
    </ListPageLayout>
  )
}
