import { Badge, Tabs, TabsList, TabsTrigger } from '@md/ui'
import { differenceInCalendarDays, parseISO } from 'date-fns'
import { useMemo, useState } from 'react'

import { ListPageLayout, RefreshButton } from '@/components/layouts'
import { StandardTable } from '@/components/table/StandardTable'
import { formatShortDay } from '@/features/subscriptions/utils/dates'
import { useBasePath } from '@/hooks/useBasePath'
import { useQueryState } from '@/hooks/useQueryState'
import { useQuery } from '@/lib/connectrpc'
import { formatMoney } from '@/lib/utils/format'
import { RenewalMode, TermLock } from '@/rpc/api/renewals/v1/models_pb'
import { listContractRenewals } from '@/rpc/api/renewals/v1/renewals-RenewalsService_connectquery'

import { SubscriptionListTabs } from './SubscriptionListTabs'

import type { Renewal } from '@/rpc/api/renewals/v1/models_pb'
import type { ColumnDef, PaginationState } from '@tanstack/react-table'

const WINDOWS = [30, 90, 180, 365]
const OPT_OUT_SOON_DAYS = 14

const lockLabel: Record<TermLock, string> = {
  [TermLock.NONE]: 'Any time',
  [TermLock.AT_TERM_END]: 'Locked',
  [TermLock.WITH_FEE]: 'Fee',
}

const daysUntil = (date: string) => differenceInCalendarDays(parseISO(date), new Date())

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

const Tile = ({ label, value, tone }: { label: string; value: number; tone?: 'warning' }) => (
  <div className="flex-1 rounded-lg border border-border px-4 py-3">
    <div className="text-xs text-muted-foreground">{label}</div>
    <div
      className={
        tone === 'warning' && value > 0
          ? 'text-xl font-semibold text-destructive'
          : 'text-xl font-semibold'
      }
    >
      {value}
    </div>
  </div>
)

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
    r => r.optOutDeadline && daysUntil(r.optOutDeadline) <= OPT_OUT_SOON_DAYS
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
          const days = daysUntil(deadline)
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
        <Tabs value={String(within)} onValueChange={setWindow}>
          <TabsList variant="ghost">
            {WINDOWS.map(days => (
              <TabsTrigger key={days} value={String(days)}>
                {days === 365 ? '12 months' : `${days} days`}
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
      }
      toolbarTrailing={
        <RefreshButton isLoading={query.isLoading} onClick={() => query.refetch()} />
      }
    >
      <div className="flex gap-3 px-3 py-3">
        <Tile
          label="Renewing"
          value={renewals.filter(r => r.mode === RenewalMode.RENEWING).length}
        />
        <Tile label="Opt-out within 14 days" value={optOutSoon} tone="warning" />
        <Tile label="Ending" value={renewals.filter(r => r.mode !== RenewalMode.RENEWING).length} />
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
