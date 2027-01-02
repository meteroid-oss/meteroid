import { Badge, cn } from '@md/ui'
import { useMemo, useState } from 'react'

import { Stat, StatStrip } from '@/components/StatStrip'
import { ListPageLayout, RefreshButton, ToolbarSelect } from '@/components/layouts'
import { StandardTable } from '@/components/table/StandardTable'
import { formatShortDay } from '@/features/subscriptions/utils/dates'
import { useBasePath } from '@/hooks/useBasePath'
import { useQueryState } from '@/hooks/useQueryState'
import { useQuery } from '@/lib/connectrpc'
import { addDaysToDay, daysBetween } from '@/lib/utils/customerDay'
import { formatMoney } from '@/lib/utils/format'
import { RenewalMode, TermLock } from '@/rpc/api/renewals/v1/models_pb'
import { listContractRenewals } from '@/rpc/api/renewals/v1/renewals-RenewalsService_connectquery'

import { SubscriptionListTabs } from './SubscriptionListTabs'

import type { Renewal } from '@/rpc/api/renewals/v1/models_pb'
import type { ColumnDef, PaginationState } from '@tanstack/react-table'

const WINDOWS = [30, 90, 180, 365]
const WINDOW_OPTIONS = WINDOWS.map(days => ({
  value: String(days),
  label: days === 365 ? '12 months' : `${days} days`,
}))
const OPT_OUT_SOON_DAYS = 14

const lockLabel: Record<TermLock, string> = {
  [TermLock.NONE]: 'Any time',
  [TermLock.AT_TERM_END]: 'Locked',
  [TermLock.WITH_FEE]: 'Fee',
}

// Days left count from the customer's today, which is the renewal date less its days left.
const daysUntil = (renewal: Renewal, date: string) =>
  daysBetween(addDaysToDay(renewal.date, -renewal.daysLeft), date)

const modeCell = (renewal: Renewal) => {
  switch (renewal.mode) {
    case RenewalMode.RENEWING:
      return 'Renews'
    case RenewalMode.CANCELLING:
      return <Badge variant="warning">Cancelling</Badge>
    default:
      return <Badge variant="secondary">Ends</Badge>
  }
}

/** Subscriptions › Renewals: the contract terms renewing or ending, by opt-out deadline. */
export const RenewalsPage = () => {
  const basePath = useBasePath()
  const [windowParam, setWindow] = useQueryState('within', '90')
  const within = WINDOWS.includes(Number(windowParam)) ? Number(windowParam) : 90
  const [pagination, setPagination] = useState<PaginationState>({ pageIndex: 0, pageSize: 25 })
  const query = useQuery(listContractRenewals, { withinDays: within })

  const renewals = useMemo(
    () =>
      [...(query.data?.renewals ?? [])].sort((a, b) =>
        (a.optOutDeadline ?? a.date).localeCompare(b.optOutDeadline ?? b.date)
      ),
    [query.data]
  )
  const optOutSoon = renewals.filter(
    r => r.optOutDeadline && daysUntil(r, r.optOutDeadline) <= OPT_OUT_SOON_DAYS
  ).length

  const columns = useMemo<ColumnDef<Renewal>[]>(
    () => [
      { header: 'Customer', accessorKey: 'customerName' },
      { header: 'Plan', accessorKey: 'planName' },
      { header: 'Term ends', cell: ({ row }) => formatShortDay(row.original.date) },
      {
        header: 'Opt-out by',
        cell: ({ row }) => {
          const deadline = row.original.optOutDeadline
          if (!deadline) return null
          const days = daysUntil(row.original, deadline)
          return (
            <span className="flex items-center gap-2">
              {formatShortDay(deadline)}
              <Badge variant={days <= OPT_OUT_SOON_DAYS ? 'destructive' : 'secondary'} size="sm">
                {days} days
              </Badge>
            </span>
          )
        },
      },
      {
        header: 'Renews for',
        cell: ({ row }) =>
          row.original.term?.autoRenew ? `${row.original.term.renewalMonths} mo` : null,
      },
      {
        header: 'Uplift',
        cell: ({ row }) =>
          row.original.term?.upliftPercent ? `+${row.original.term.upliftPercent}%` : null,
      },
      {
        header: 'MRR',
        cell: ({ row }) => formatMoney(Number(row.original.mrrCents), row.original.currency),
      },
      {
        header: 'Cancellation',
        cell: ({ row }) => (row.original.term ? lockLabel[row.original.term.lock] : null),
      },
      { header: 'Renewal', cell: ({ row }) => modeCell(row.original) },
    ],
    []
  )

  const page = renewals.slice(
    pagination.pageIndex * pagination.pageSize,
    (pagination.pageIndex + 1) * pagination.pageSize
  )

  return (
    <ListPageLayout
      title="Subscriptions"
      tabs={<SubscriptionListTabs value="renewals" />}
      toolbar={
        <ToolbarSelect
          label="Within"
          value={String(within)}
          options={WINDOW_OPTIONS}
          onChange={setWindow}
        />
      }
      toolbarTrailing={
        <RefreshButton isLoading={query.isLoading} onClick={() => query.refetch()} />
      }
    >
      <div className="shrink-0 p-3">
        <StatStrip label="Renewals">
          <Stat
            label="Renewing"
            value={renewals.filter(r => r.mode === RenewalMode.RENEWING).length}
            loading={query.isLoading}
          />
          <Stat
            label="Opt-out within 14 days"
            value={
              <span className={cn('tabular-nums', optOutSoon > 0 && 'text-destructive')}>
                {optOutSoon}
              </span>
            }
            loading={query.isLoading}
          />
          <Stat
            label="Ending"
            value={renewals.filter(r => r.mode !== RenewalMode.RENEWING).length}
            loading={query.isLoading}
          />
        </StatStrip>
      </div>
      <StandardTable
        columns={columns}
        data={page}
        pagination={pagination}
        setPagination={setPagination}
        totalCount={renewals.length}
        isLoading={query.isLoading}
        emptyMessage="No term renews or ends in this window."
        rowLink={row => `${basePath}/subscriptions/${row.original.subscriptionId}`}
      />
    </ListPageLayout>
  )
}
