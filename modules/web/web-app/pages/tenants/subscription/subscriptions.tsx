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
import { ViewsBar } from '@/features/listviews/ViewsBar'
import { VIEW_PARAM, useSavedViews } from '@/features/listviews/useSavedViews'
import { EMPTY_VIEW_CONFIG } from '@/features/listviews/viewConfig'
import { SubscriptionsTable } from '@/features/subscriptions'
import { SubscriptionsImportModal } from '@/features/subscriptions/modals/SubscriptionsImportModal'
import { SubscriptionListTabs } from '@/features/subscriptions/renewals/SubscriptionListTabs'
import {
  TRIALS_ENDING_DAYS,
  TRIAL_DAYS_SERDE,
  parseTrialView,
  trialEndingChipLabel,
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

import type { ViewPreset } from '@/features/listviews/useSavedViews'
import type { SortingState } from '@tanstack/react-table'

const DEFAULT_STATUSES = ['pending', 'trialing', 'active']

/**
 * The list's segments, as built-in views in its footer (after "All subscriptions"): each applies
 * the trial filter its header tab applied before.
 */
const PRESETS: ViewPreset[] = [
  { id: 'builtin:trials-ending', name: 'Trials ending', config: preset({ trial: 'ending' }) },
  {
    id: 'builtin:awaiting-payment',
    name: 'Awaiting payment',
    config: preset({ trial: 'awaiting_payment' }),
  },
  {
    id: 'builtin:awaiting-decision',
    name: 'Awaiting decision',
    config: preset({ trial: 'awaiting_decision' }),
  },
]

function preset(quick: Record<string, string>) {
  return { ...EMPTY_VIEW_CONFIG, quick }
}

/** The chip a trial view shows, so the list says what it is narrowed to. */
const trialViewChip = (view: string, days: number) =>
  view === 'ending'
    ? trialEndingChipLabel(days)
    : view === 'awaiting_payment'
      ? 'Trial awaiting payment'
      : 'Trial awaiting decision'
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
const QUICK_KEYS = ['status', 'trial', 'trial_days', 'cancelling', 'plan_change']
const cancellingSerde = {
  serialize: (value: boolean) => (value ? '1' : ''),
  deserialize: (value: string) => value === '1' || value === 'true',
}
const planChangeSerde = {
  serialize: (value: boolean) => (value ? 'scheduled' : ''),
  deserialize: (value: string) => value === 'scheduled',
}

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
  const [, setSearchParams] = useSearchParams()
  const [trialParam] = useQueryState('trial', 'all')
  const trialView = parseTrialView(trialParam)
  const [trialDaysParam] = useQueryState(
    'trial_days',
    TRIALS_ENDING_DAYS,
    TRIAL_DAYS_SERDE
  )
  const trialDays = trialView === 'ending' ? trialDaysParam : TRIALS_ENDING_DAYS
  const [cancelling, setCancelling] = useQueryState('cancelling', false, cancellingSerde)
  const [planChangeScheduled, setPlanChangeScheduled] = useQueryState(
    'plan_change',
    false,
    planChangeSerde
  )
  // A trial or pending-change view lists every status it matches, some of which (trial expired)
  // the default selection hides.
  const byStatus = trialView === 'all' && !cancelling && !planChangeScheduled
  // The window belongs to the ending view: one URL update, so switching views drops it.
  const selectTrialView = useCallback(
    (value: string) =>
      setSearchParams(prev => {
        const next = new URLSearchParams(prev)
        if (value === 'all') next.delete('trial')
        else next.set('trial', value)
        next.delete('trial_days')
        return next
      }),
    [setSearchParams]
  )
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
    presets: PRESETS,
  })
  const queryEnabled = savedViews.ready && requestFilters.ready

  useResetPageOnChange(setPagination, [
    debouncedSearch,
    statusFilter,
    trialView,
    trialDays,
    cancelling,
    planChangeScheduled,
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

  const subscriptionsQuery = useQuery(
    listSubscriptions,
    {
      pagination: {
        perPage: pagination.pageSize,
        page: pagination.pageIndex,
      },
      status: byStatus ? statusFilter.map(mapSubscriptionStatusToGrpc) : [],
      trial: trialListFilter(trialView, trialDays),
      cancelling,
      planChangeScheduled,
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
  // Back to the list as it opens: no search, no filters, no view.
  const clearAll = () => {
    setSearch('')
    setSearchParams(new URLSearchParams({ [VIEW_PARAM]: 'all' }))
  }

  const isEmpty =
    defaultViewEmpty &&
    anySubscriptionQuery.isSuccess &&
    Number(anySubscriptionQuery.data?.paginationMeta?.totalItems ?? 0) === 0

  return (
    <ListPageLayout
      title="Subscriptions"
      tabs={<SubscriptionListTabs value="list" />}
      actions={
        isExpress ? undefined : (
          <>
            <Slot name="subscriptionList.actions" />
            <Button variant="outline" size="sm" onClick={() => setImportVisible(true)}>
              Import
            </Button>
            <Gate perm="billing:subscriptions:manage">
              <Button asChild variant="primary" size="sm" hasIcon>
                <Link to="create">
                  <AddIcon /> New subscription
                </Link>
              </Button>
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
              byStatus
                ? [
                    {
                      field: STATUS_FIELD,
                      values: statusFilter,
                      set: setStatusFilter,
                      // Every status but the ended ones, with no chip until it changes.
                      defaultValues: DEFAULT_STATUSES,
                    },
                  ]
                : []
            }
            entityGroup="Properties"
          />
          {/* A trial view (a footer preset, or a link) shows as a chip: what the list is narrowed to. */}
          {trialView !== 'all' && (
            <ContextChip
              label={trialViewChip(trialView, trialDays)}
              onRemove={() => selectTrialView('all')}
              removeLabel="Show every subscription"
            />
          )}
          {cancelling && (
            <ContextChip
              label="Cancelling"
              onRemove={() => setCancelling(false)}
              removeLabel="Show subscriptions whether cancelling or not"
            />
          )}
          {planChangeScheduled && (
            <ContextChip
              label="Plan change scheduled"
              onRemove={() => setPlanChangeScheduled(false)}
              removeLabel="Show subscriptions whether a plan change is scheduled or not"
            />
          )}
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
                  Import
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
          totalIsLowerBound={subscriptionsQuery.data?.paginationMeta?.totalIsLowerBound}
          pagination={pagination}
          setPagination={setPagination}
          isLoading={isLoading}
          sorting={sorting}
          onSortingChange={handleSortingChange}
          trialColumns={trialView !== 'all'}
          emptyMessage={
            <span className="flex flex-col items-center gap-2">
              <span className="font-medium text-foreground">
                No subscriptions match these filters
              </span>
              <Button type="button" variant="secondary" size="sm" onClick={clearAll}>
                Clear filters
              </Button>
            </span>
          }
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

// The statuses the list leaves out until ticked: after a hairline, unticked by default.
const STATUS_FIELD = optionField('status', 'Status', [
  { label: 'Pending', value: 'pending' },
  { label: 'Trialing', value: 'trialing' },
  { label: 'Active', value: 'active' },
  { label: 'Canceled', value: 'canceled', outByDefault: true },
  { label: 'Aborted', value: 'aborted', outByDefault: true },
  { label: 'Ended', value: 'ended', outByDefault: true },
  { label: 'Trial expired', value: 'trial_expired', outByDefault: true },
  { label: 'Errored', value: 'errored', outByDefault: true },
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
