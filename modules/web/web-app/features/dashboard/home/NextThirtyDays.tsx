import { Skeleton, cn } from '@md/ui'
import { useMemo } from 'react'
import { Link } from 'react-router'

import { useModule } from '@/edition'
import { LoadError } from '@/features/dashboard/home/LoadError'
import { ScheduledInvoicing } from '@/features/dashboard/home/ScheduledInvoicing'
import {
  dayRange,
  daysIncluded,
  formatCount,
  moneyFormatter,
  plural,
  signedMoney,
  toDate,
} from '@/features/dashboard/home/format'
import { HAIR, HOME_BOX, SECTION_HEAD, SECTION_TITLE } from '@/features/dashboard/home/homeStyles'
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
  /** What it amounts to, on the right; neutral: the label says which way. */
  value: string
  detail: string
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

const subscriptionsWord = (n: bigint | number) =>
  `${formatCount(n)} ${plural(n, 'subscription', 'subscriptions')}`

/**
 * What the next 30 days hold besides invoicing: renewals, trials converting, discounts ending,
 * plan changes, contracts ending, credit expiring. Trials ending without a card are in Needs
 * attention only.
 */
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
      value: `${money(renewals.arr)} ARR`,
      detail: join([
        subscriptionsWord(renewals.subscriptions),
        renewals.withPriceChange > 0n &&
          `${formatCount(renewals.withPriceChange)} with a price change`,
      ]),
      href: retention ? 'retention' : undefined,
    })
  }

  const trials = data.trialsConverting
  if (trials && trials.subscriptions > 0n) {
    rows.push({
      id: 'trials-converting',
      label: 'Trials converting',
      value: `${signedMoney(money, Number(trials.mrr))} MRR`,
      detail: `${formatCount(trials.subscriptions)} ${plural(trials.subscriptions, 'trial', 'trials')}, if all convert`,
      href: `subscriptions?trial=ending&trial_days=${windowDays}`,
    })
  }

  const discounts = data.discountsEnding
  if (discounts && discounts.subscriptions > 0n) {
    rows.push({
      id: 'discounts-ending',
      label: 'Discounts ending',
      value: `${signedMoney(money, Number(discounts.mrrIncrease))} MRR`,
      detail: subscriptionsWord(discounts.subscriptions),
      href: 'offers/coupons',
    })
  }

  const planChanges = data.planChanges
  if (planChanges && planChanges.subscriptions > 0n) {
    rows.push({
      id: 'plan-changes',
      label: 'Plan changes',
      value: `${signedMoney(money, Number(planChanges.mrrChange))} MRR`,
      detail: `${formatCount(planChanges.subscriptions)} scheduled`,
      href: 'subscriptions?plan_change=scheduled',
    })
  }

  const ending = data.ending
  if (ending && ending.subscriptions > 0n) {
    const shown = ending.customers.slice(0, SHOWN_CUSTOMERS)
    const more = ending.customers.length - shown.length
    rows.push({
      id: 'contracts-ending',
      label: 'Contracts ending',
      value: `${signedMoney(money, -Number(ending.mrr))} MRR`,
      detail: join([
        `${formatCount(ending.subscriptions)} without renewal`,
        ...shown.map(customer => customer.name),
        more > 0 && `${formatCount(more)} more`,
      ]),
    })
  }

  const commitments = data.commitments
  if (commitments && (commitments.creditGrants > 0n || commitments.minimumsEnding > 0n)) {
    const grants = Number(commitments.creditGrants)
    const minimums = Number(commitments.minimumsEnding)
    rows.push({
      id: 'credit-expiring',
      label: grants > 0 ? 'Credit expiring' : 'Minimums ending',
      value: grants > 0 ? money(commitments.remaining) : formatCount(minimums),
      detail: join([
        grants > 0 &&
          `${formatCount(grants)} ${plural(grants, 'grant', 'grants')} · ${money(commitments.remaining)} of ${money(commitments.granted)} left`,
        grants > 0 &&
          minimums > 0 &&
          `${formatCount(minimums)} ${plural(minimums, 'minimum ends', 'minimums end')}`,
        grants === 0 && commitments.customers.length === 1 && commitments.customers[0].name,
      ]),
      href: 'customers/wallets',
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
      <p className="py-6 text-center text-[13px] text-muted-foreground">Nothing scheduled</p>
    ) : (
      <ul>
        {rows.map(row => (
          <li key={row.id} className={cn('border-b-[0.5px] last:border-b-0', HAIR)}>
            <OutlookRowItem row={row} />
          </li>
        ))}
      </ul>
    )

  const loading = permissions.isLoading || query.isLoading
  const invoicingColumn = (
    <ScheduledInvoicing days={invoicing?.days ?? []} total={invoicing?.total ?? 0n} money={money} />
  )

  return (
    // Always the next 30 days, whatever the Overview's period.
    <section aria-labelledby="home-next-30" className="flex flex-col gap-4">
      <div className={SECTION_HEAD}>
        <h2 id="home-next-30" className={SECTION_TITLE}>
          Next 30 days
        </h2>
        {from && to && (
          <span className="text-[13px] text-muted-foreground tabular-nums">
            {dayRange(from, to)}
          </span>
        )}
      </div>
      <div className={HOME_BOX}>
        {loading ? (
          <div className="p-4">
            <Skeleton height={200} width="100%" />
          </div>
        ) : query.isError ? (
          <LoadError onRetry={() => query.refetch()} className="px-4 py-3" />
        ) : nothing ? (
          <p className="py-6 text-center text-[13px] text-muted-foreground">Nothing scheduled</p>
        ) : !showsInvoicing ? (
          <div className="max-h-[340px] overflow-y-auto">{rowList}</div>
        ) : !listsRows ? (
          <div className="h-[300px] px-[18px] pb-4 pt-3.5">{invoicingColumn}</div>
        ) : (
          <div className="grid grid-cols-1 md:grid-cols-2">
            <div
              className={cn(
                'flex min-h-[300px] flex-col border-b-[0.5px] px-[18px] pb-4 pt-3.5 md:border-b-0 md:border-r-[0.5px]',
                HAIR
              )}
            >
              {invoicingColumn}
            </div>
            <div className="max-h-[340px] min-h-[300px] overflow-y-auto">{rowList}</div>
          </div>
        )}
      </div>
    </section>
  )
}

/** A row: its name and value, one short line under them. */
const OutlookRowItem = ({ row }: { row: OutlookRow }) => {
  const basePath = useBasePath()
  const content = (
    <>
      <span className="truncate text-[13px] font-medium">{row.label}</span>
      <span className="text-[13px] tabular-nums">{row.value}</span>
      <span className="col-span-2 truncate text-xs text-muted-foreground" title={row.detail}>
        {row.detail}
      </span>
    </>
  )
  // The row's hover runs to the column's edges; its text keeps the column's 18px inset.
  const className = 'grid grid-cols-[minmax(0,1fr)_auto] gap-x-3 gap-y-0.5 px-[18px] py-2.5'
  if (!row.href) return <div className={className}>{content}</div>
  return (
    <Link
      to={`${basePath}/${row.href}`}
      className={cn(
        className,
        'transition-colors hover:bg-foreground/[0.04] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring'
      )}
    >
      {content}
    </Link>
  )
}
