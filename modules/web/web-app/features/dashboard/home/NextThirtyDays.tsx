import { Skeleton, cn } from '@md/ui'
import { useMemo } from 'react'
import { Link } from 'react-router'

import { useModule } from '@/edition'
import { FrameEmpty } from '@/features/customers/cards/ContainedTableSection'
import { FRAME_RULE_ABOVE, TabFrame, TabSection } from '@/features/customers/cards/TabSection'
import { LoadError } from '@/features/dashboard/home/LoadError'
import { ScheduledInvoicing } from '@/features/dashboard/home/ScheduledInvoicing'
import {
  dayRange,
  daysIncluded,
  formatCompactCount,
  formatCount,
  moneyFormatter,
  plural,
  signedMoney,
  toDate,
} from '@/features/dashboard/home/format'
import { useBasePath } from '@/hooks/useBasePath'
import { entitlementCodes, useEntitlement } from '@/hooks/useEntitlement'
import { usePermissions } from '@/hooks/usePermissions'
import { useQuery } from '@/lib/connectrpc'
import { HomeOutlookRowKey } from '@/rpc/api/stats/v1/home_pb'
import { homeOutlook } from '@/rpc/api/stats/v1/stats-StatsService_connectquery'

import type { Money } from '@/features/dashboard/home/format'
import type { HomeOutlookResponse } from '@/rpc/api/stats/v1/home_pb'

interface OutlookRow {
  id: string
  label: string
  detail: string
  count: number
  href?: string
}

const SHOWN_CUSTOMERS = 2

// The permissions the outlook's rows read (the server withholds the rest): commitments are
// customers', every other row subscriptions'.
const OUTLOOK_PERMISSIONS = ['billing:subscriptions:read', 'customers:read']

const LISTED_ROWS = [
  HomeOutlookRowKey.RENEWALS,
  HomeOutlookRowKey.ENDING,
  HomeOutlookRowKey.PLAN_CHANGES,
  HomeOutlookRowKey.TRIALS_CONVERTING,
  HomeOutlookRowKey.COMMITMENTS,
  HomeOutlookRowKey.DISCOUNTS_ENDING,
]

const join = (parts: (string | false | undefined)[]) => parts.filter(Boolean).join(' · ')

const outlookRows = (
  data: HomeOutlookResponse,
  money: Money,
  { retention, windowDays }: { retention: boolean; windowDays: number }
): OutlookRow[] => {
  const rows: OutlookRow[] = []

  const renewals = data.renewals
  if (renewals && renewals.subscriptions > 0n) {
    rows.push({
      id: 'renewals',
      label: 'Renewals',
      count: Number(renewals.subscriptions),
      detail: join([
        `${money(renewals.arr)} ARR`,
        renewals.withPriceChange > 0n &&
          `${formatCount(renewals.withPriceChange)} with a price change`,
      ]),
      href: retention ? 'retention' : undefined,
    })
  }

  const ending = data.ending
  if (ending && ending.subscriptions > 0n) {
    const shown = ending.customers.slice(0, SHOWN_CUSTOMERS)
    const more = ending.customers.length - shown.length
    rows.push({
      id: 'ending',
      label: 'Ending',
      count: Number(ending.subscriptions),
      detail:
        shown.length > 0
          ? join([
              ...shown.map(customer => `${customer.name} ${money(customer.amount)}`),
              more > 0 && `${formatCount(more)} more`,
            ])
          : `${money(ending.mrr)} MRR`,
    })
  }

  const planChanges = data.planChanges
  if (planChanges && planChanges.subscriptions > 0n) {
    rows.push({
      id: 'plan-changes',
      label: 'Scheduled plan changes',
      count: Number(planChanges.subscriptions),
      detail: `${signedMoney(money, Number(planChanges.mrrChange))} MRR net`,
      href: 'subscriptions?plan_change=scheduled',
    })
  }

  const trials = data.trialsConverting
  if (trials && trials.subscriptions > 0n) {
    rows.push({
      id: 'trials-converting',
      label: 'Trials converting',
      count: Number(trials.subscriptions),
      detail: `${money(trials.mrr)} MRR if all convert`,
      href: `subscriptions?trial=ending&trial_days=${windowDays}`,
    })
  }

  const commitments = data.commitments
  const commitmentCount = commitments
    ? Number(commitments.creditGrants) + Number(commitments.minimumsEnding)
    : 0
  if (commitments && commitmentCount > 0) {
    const minimums = Number(commitments.minimumsEnding)
    rows.push({
      id: 'commitments',
      label: 'Commitments',
      count: commitmentCount,
      detail: join([
        commitments.customers.length === 1 && commitments.customers[0].name,
        commitments.creditGrants > 0n &&
          `${money(commitments.remaining)} of ${money(commitments.granted)} left`,
        minimums > 0 &&
          `${formatCount(minimums)} ${plural(minimums, 'minimum ends', 'minimums end')}`,
      ]),
      href: 'customers/wallets',
    })
  }

  const discounts = data.discountsEnding
  if (discounts && discounts.subscriptions > 0n) {
    rows.push({
      id: 'discounts-ending',
      label: 'Discounts ending',
      count: Number(discounts.subscriptions),
      detail: `${signedMoney(money, Number(discounts.mrrIncrease))} MRR when they end`,
      href: 'offers/coupons',
    })
  }

  return rows
}

export const NextThirtyDays = () => {
  const permissions = usePermissions()
  const reads = !permissions.isLoading && OUTLOOK_PERMISSIONS.some(perm => permissions.has(perm))
  const query = useQuery(homeOutlook, undefined, { enabled: reads })
  const retentionShipped = useModule('retention') !== undefined
  const retentionOpen = useEntitlement(entitlementCodes.RETENTION)
  const data = query.data
  const money = useMemo(() => moneyFormatter(data?.currency ?? ''), [data?.currency])

  if (!permissions.isLoading && !reads) return null

  const withheld = new Set(data?.withheld ?? [])
  const showsInvoicing = !withheld.has(HomeOutlookRowKey.INVOICING)
  const listsRows = LISTED_ROWS.some(key => !withheld.has(key))
  if (data && !showsInvoicing && !listsRows) return null

  const from = toDate(data?.from)
  const to = toDate(data?.to)
  const rows = data
    ? outlookRows(data, money, {
        retention: retentionShipped && retentionOpen,
        windowDays: from && to ? daysIncluded(from, to) : 30,
      })
    : []
  const invoicing = data?.invoicing
  const nothing = rows.length === 0 && (invoicing?.total ?? 0n) === 0n
  const rowList =
    rows.length === 0 ? (
      <FrameEmpty>Nothing scheduled</FrameEmpty>
    ) : (
      <ul>
        {rows.map(row => (
          <li key={row.id}>
            <OutlookRowItem row={row} />
          </li>
        ))}
      </ul>
    )
  const loading = permissions.isLoading || query.isLoading

  return (
    <TabSection
      title="Next 30 days"
      actions={
        from &&
        to && (
          <span className="text-xs text-muted-foreground tabular-nums">{dayRange(from, to)}</span>
        )
      }
    >
      {!loading && !query.isError && nothing ? (
        <p className="py-6 text-center text-[13px] text-muted-foreground">Nothing scheduled</p>
      ) : (
        <TabFrame>
          {loading ? (
            <div className={cn(FRAME_RULE_ABOVE, 'p-4')}>
              <Skeleton height={160} width="100%" />
            </div>
          ) : query.isError ? (
            <LoadError
              onRetry={() => query.refetch()}
              className={cn(FRAME_RULE_ABOVE, 'px-3.5 py-2')}
            />
          ) : !showsInvoicing ? (
            rowList
          ) : !listsRows ? (
            <div className={cn(FRAME_RULE_ABOVE, 'min-w-0 p-4')}>
              <ScheduledInvoicing
                days={invoicing?.days ?? []}
                total={invoicing?.total ?? 0n}
                money={money}
              />
            </div>
          ) : (
            <div className="grid grid-cols-1 lg:grid-cols-3">
              <div className="min-w-0 p-4 lg:col-span-2">
                <ScheduledInvoicing
                  days={invoicing?.days ?? []}
                  total={invoicing?.total ?? 0n}
                  money={money}
                />
              </div>
              <div className="min-w-0 lg:border-l-[0.5px] lg:border-foreground/[0.08]">
                {rowList}
              </div>
            </div>
          )}
        </TabFrame>
      )}
    </TabSection>
  )
}

const OutlookRowItem = ({ row }: { row: OutlookRow }) => {
  const basePath = useBasePath()
  const content = (
    <>
      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="truncate text-[13px] font-medium">{row.label}</span>
        <span className="truncate text-xs text-muted-foreground tabular-nums" title={row.detail}>
          {row.detail}
        </span>
      </span>
      <span className="font-display text-[13px] font-medium tabular-nums">
        {formatCompactCount(row.count)}
      </span>
    </>
  )
  const className = cn(FRAME_RULE_ABOVE, 'flex items-center gap-3 py-2.5 pl-3.5 pr-3')
  if (!row.href) return <div className={className}>{content}</div>
  return (
    <Link
      to={`${basePath}/${row.href}`}
      className={cn(
        className,
        'transition-colors hover:bg-foreground/[0.025] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring'
      )}
    >
      {content}
    </Link>
  )
}
