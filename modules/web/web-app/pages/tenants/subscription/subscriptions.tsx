import { Button, Tabs, TabsList, TabsTrigger } from '@md/ui'
import { FileUpIcon } from 'lucide-react'
import { useCallback, useState } from 'react'
import { Link } from 'react-router'

import { Gate } from '@/components/Gate'
import { EmptyState } from '@/components/empty-state/EmptyState'
import { AddIcon } from '@/components/icons/AppIcons'
import { ListPageLayout, ListToolbarSearch, RefreshButton } from '@/components/layouts'
import { Slot, hasSlot } from '@/edition'
import { useCustomPropertyColumns } from '@/features/customproperties/useCustomPropertyColumns'
import { FilterBar, optionField } from '@/features/filters/FilterBar'
import { useEntityFilters } from '@/features/filters/useEntityFilters'
import { useRequestFilters } from '@/features/filters/useRequestFilters'
import { ViewsBar } from '@/features/listviews/ViewsBar'
import { useSavedViews } from '@/features/listviews/useSavedViews'
import { SubscriptionsTable } from '@/features/subscriptions'
import { SubscriptionsImportModal } from '@/features/subscriptions/modals/SubscriptionsImportModal'
import {
  TRIAL_VIEWS,
  parseTrialView,
  trialListFilter,
} from '@/features/subscriptions/trial/trialList'
import { useDebounceValue } from '@/hooks/useDebounce'
import { useIsExpressOrganization } from '@/hooks/useIsExpressOrganization'
import { ALL_OR_LIST_SERDE, useQueryState } from '@/hooks/useQueryState'
import { useListPagination, useResetPageOnChange } from '@/hooks/useTablePreferences'
import { useQuery } from '@/lib/connectrpc'
import { sortingStateToOrderBy } from '@/lib/utils/sorting'
import { CustomPropertyEntityType } from '@/rpc/api/customproperties/v1/models_pb'
import { EntityListType } from '@/rpc/api/listviews/v1/models_pb'
import { SubscriptionStatus } from '@/rpc/api/subscriptions/v1/models_pb'
import { listSubscriptions } from '@/rpc/api/subscriptions/v1/subscriptions-SubscriptionsService_connectquery'

import type { SortingState } from '@tanstack/react-table'

const DEFAULT_STATUSES = ['pending', 'trialing', 'active']
const ALL_STATUSES = [
  'pending',
  'trialing',
  'active',
  'canceled',
  'aborted',
  'ended',
  'trial_expired',
  'errored',
]

const sameValues = (a: string[], b: string[]) =>
  a.length === b.length && a.every(value => b.includes(value))
const DEFAULT_SORTING: SortingState = []
// URL params captured by saved views as quick filters.
const QUICK_KEYS = ['status', 'trial']

export const Subscriptions = () => {
  const isExpress = useIsExpressOrganization()
  const [search, setSearch] = useState('')
  const [importVisible, setImportVisible] = useState(false)
  const [sorting, setSorting] = useState<SortingState>(DEFAULT_SORTING)
  const debouncedSearch = useDebounceValue(search, 400)

  const [pagination, setPagination] = useListPagination()
  const [statusFilter, setStatusFilter] = useQueryState(
    'status',
    DEFAULT_STATUSES,
    ALL_OR_LIST_SERDE
  )
  const [trialParam, setTrialParam] = useQueryState('trial', 'all')
  const trialView = parseTrialView(trialParam)
  // A trial view lists every status: awaiting payment is a status the default selection hides.
  const byStatus = trialView === 'all'
  const [filters, setFilters] = useEntityFilters()
  const requestFilters = useRequestFilters(CustomPropertyEntityType.SUBSCRIPTION, filters)
  const { hiddenIds: cpHiddenIds } = useCustomPropertyColumns(CustomPropertyEntityType.SUBSCRIPTION)
  const savedViews = useSavedViews({
    listType: EntityListType.SUBSCRIPTION,
    quickKeys: QUICK_KEYS,
    filters,
    sorting,
    setSorting,
    defaultSorting: DEFAULT_SORTING,
    tableKey: 'subscriptions',
    defaultHidden: cpHiddenIds,
  })
  const queryEnabled = savedViews.ready && requestFilters.ready

  useResetPageOnChange(setPagination, [debouncedSearch, statusFilter, trialView, filters])

  const handleSortingChange = useCallback(
    (updaterOrValue: SortingState | ((old: SortingState) => SortingState)) => {
      setSorting(prev =>
        typeof updaterOrValue === 'function' ? updaterOrValue(prev) : updaterOrValue
      )
      setPagination(prev => ({ ...prev, pageIndex: 0 }))
    },
    [setPagination]
  )

  const subscriptionsQuery = useQuery(
    listSubscriptions,
    {
      pagination: {
        perPage: pagination.pageSize,
        page: pagination.pageIndex,
      },
      status: byStatus ? statusFilter.map(mapSubscriptionStatusToGrpc) : [],
      trial: trialListFilter(trialView),
      search: debouncedSearch.length > 0 ? debouncedSearch : undefined,
      orderBy: sortingStateToOrderBy(sorting),
      filters: requestFilters.protoFilters,
    },
    { enabled: queryEnabled }
  )

  const data = subscriptionsQuery.data?.subscriptions ?? []
  const count = Number(subscriptionsQuery.data?.paginationMeta?.totalItems ?? 0)
  const isLoading = subscriptionsQuery.isLoading || !queryEnabled
  // No subscription at all gets the empty state. The default view hides ended and canceled ones,
  // so when it is empty one subscription of any status is looked for first.
  const isNarrowed =
    !!debouncedSearch ||
    !sameValues(statusFilter, DEFAULT_STATUSES) ||
    !byStatus ||
    filters.length > 0 ||
    !!savedViews.activeView
  const defaultViewEmpty =
    !isNarrowed && pagination.pageIndex === 0 && subscriptionsQuery.isSuccess && count === 0
  const anySubscriptionQuery = useQuery(
    listSubscriptions,
    {
      pagination: { perPage: 1, page: 0 },
      status: ALL_STATUSES.map(mapSubscriptionStatusToGrpc),
    },
    { enabled: defaultViewEmpty }
  )
  const isEmpty =
    defaultViewEmpty &&
    anySubscriptionQuery.isSuccess &&
    Number(anySubscriptionQuery.data?.paginationMeta?.totalItems ?? 0) === 0

  return (
    <ListPageLayout
      title="Subscriptions"
      tabs={
        <Tabs value={trialView} onValueChange={setTrialParam}>
          <TabsList variant="ghost">
            {TRIAL_VIEWS.map(view => (
              <TabsTrigger key={view.value} value={view.value}>
                {view.label}
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
      }
      actions={
        isExpress ? undefined : (
          <>
            <Slot name="subscriptionList.actions" />
            <Button variant="secondary" size="sm" onClick={() => setImportVisible(true)}>
              <FileUpIcon className="h-4 w-4 mr-2" />
              Import CSV
            </Button>
            <Gate perm="billing:subscriptions:manage">
              <Link to="create">
                <Button variant="primary" size="sm" hasIcon>
                  <AddIcon /> New subscription
                </Button>
              </Link>
            </Gate>
          </>
        )
      }
      footer={<ViewsBar views={savedViews} entityLabel="subscriptions" />}
      toolbar={
        <>
          <ListToolbarSearch
            value={search}
            onChange={setSearch}
            placeholder="Search subscriptions"
          />
          <FilterBar
            entityType={CustomPropertyEntityType.SUBSCRIPTION}
            filters={filters}
            onChange={setFilters}
            local={
              byStatus ? [{ field: STATUS_FIELD, values: statusFilter, set: setStatusFilter }] : []
            }
            entityGroup="Properties"
          />
        </>
      }
      toolbarTrailing={
        <RefreshButton isLoading={isLoading} onClick={() => subscriptionsQuery.refetch()} />
      }
    >
      {isEmpty ? (
        <EmptyState
          title="No subscriptions yet"
          description="Subscribe a customer to a plan to start billing them on a schedule."
          scene="subscriptions"
          actions={
            isExpress ? undefined : (
              <div className="flex items-center gap-2">
                <Button size="sm" variant="secondary" onClick={() => setImportVisible(true)}>
                  Import CSV
                </Button>
                <Gate perm="billing:subscriptions:manage">
                  <Button size="sm" variant="default" asChild>
                    <Link to="create">New subscription</Link>
                  </Button>
                </Gate>
              </div>
            )
          }
        />
      ) : (
        <SubscriptionsTable
          tableKey="subscriptions"
          columnState={savedViews.columnState}
          data={data}
          totalCount={count}
          pagination={pagination}
          setPagination={setPagination}
          isLoading={isLoading}
          sorting={sorting}
          onSortingChange={handleSortingChange}
          trialColumns={!byStatus}
          chart={
            hasSlot('listPage.metricStrip') ? (
              <Slot name="listPage.metricStrip" metricKey="active_subscriptions" />
            ) : undefined
          }
        />
      )}
      <SubscriptionsImportModal
        openState={[importVisible, setImportVisible]}
        onSuccess={() => subscriptionsQuery.refetch()}
      />
    </ListPageLayout>
  )
}

const STATUS_FIELD = optionField('status', 'Status', [
  { label: 'Pending', value: 'pending' },
  { label: 'Trialing', value: 'trialing' },
  { label: 'Active', value: 'active' },
  { label: 'Canceled', value: 'canceled' },
  { label: 'Aborted', value: 'aborted' },
  { label: 'Ended', value: 'ended' },
  { label: 'Trial expired', value: 'trial_expired' },
  { label: 'Errored', value: 'errored' },
])

function mapSubscriptionStatusToGrpc(s: string): SubscriptionStatus {
  switch (s) {
    case 'pending':
      return SubscriptionStatus.PENDING
    case 'trialing':
      return SubscriptionStatus.TRIALING
    case 'active':
      return SubscriptionStatus.ACTIVE
    case 'canceled':
      return SubscriptionStatus.CANCELED
    case 'aborted':
      return SubscriptionStatus.ABORTED
    case 'ended':
      return SubscriptionStatus.ENDED
    case 'trial_expired':
      return SubscriptionStatus.TRIAL_EXPIRED
    case 'errored':
      return SubscriptionStatus.ERRORED
    default:
      throw new Error(`Unknown status: ${s}`)
  }
}
