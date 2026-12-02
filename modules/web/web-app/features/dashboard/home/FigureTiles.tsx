import { Skeleton, cn } from '@md/ui'
import { Link } from 'react-router'

import { Sparkline } from '@/components/charts/Sparkline'
import { deltaTone, toneClass } from '@/components/charts/format'
import { DashboardCard, DashboardCardTitle } from '@/features/dashboard/cards/DashboardCard'
import {
  formatCount,
  moneyFormatter,
  plural,
  shortDay,
  signed,
  signedMoney,
  signedPercent,
  toDate,
} from '@/features/dashboard/home/format'
import { RANGE_PERIOD, useHomeFigures } from '@/features/dashboard/home/range'
import { useBasePath } from '@/hooks/useBasePath'

import type { DeltaTone } from '@/components/charts/format'
import type { HomeRangeKey } from '@/features/dashboard/home/range'
import type { HomeFigure, HomeFiguresResponse } from '@/rpc/api/stats/v1/home_pb'

interface Tile {
  id: string
  label: string
  value: string
  change: string
  tone: DeltaTone
  basis: string
  series: number[]
  href?: string
}

const SPARK_HEIGHT = 24

const num = (value: bigint | undefined) => Number(value ?? 0n)

const deltaOf = (figure: HomeFigure | undefined) => num(figure?.value) - num(figure?.comparison)

/** The change against a non-zero comparison as a percent, else as the difference itself. */
const relativeChange = (figure: HomeFigure | undefined, absolute: (delta: number) => string) => {
  const delta = deltaOf(figure)
  const comparison = num(figure?.comparison)
  if (comparison !== 0) return signedPercent(delta / Math.abs(comparison))
  return delta === 0 ? '—' : absolute(delta)
}

const buildTiles = (data: HomeFiguresResponse, range: HomeRangeKey): Tile[] => {
  const money = moneyFormatter(data.currency)
  const from = toDate(data.from)
  const since = from ? `vs ${shortDay(from)}` : ''
  const period = RANGE_PERIOD[range]
  const series = (figure: HomeFigure | undefined) => (figure?.series ?? []).map(Number)

  const mrrDelta = deltaOf(data.mrr)
  const mrrComparison = num(data.mrr?.comparison)

  const breakdown = data.netNewBreakdown
  const inflow =
    num(breakdown?.newBusiness?.value) +
    num(breakdown?.expansion?.value) +
    num(breakdown?.reactivation?.value)
  const outflow =
    Math.abs(num(breakdown?.contraction?.value)) + Math.abs(num(breakdown?.churn?.value))

  const cash = num(data.cashCollected?.value)
  const invoiced = num(data.invoiced?.value)

  const overdueDelta = deltaOf(data.overdue)
  const overdueInvoices = num(data.overdueInvoices)

  return [
    {
      id: 'mrr',
      label: 'MRR',
      value: money(num(data.mrr?.value)),
      change:
        mrrComparison !== 0
          ? `${signedMoney(money, mrrDelta)} · ${signedPercent(mrrDelta / Math.abs(mrrComparison))}`
          : signedMoney(money, mrrDelta),
      tone: deltaTone(mrrDelta, 'higher_is_better'),
      basis: since,
      series: series(data.mrr),
    },
    {
      id: 'net-new-mrr',
      label: 'Net new MRR',
      value: signedMoney(money, num(data.netNewMrr?.value)),
      change: `+${money(inflow)} in · ${signedMoney(money, -outflow)} out`,
      tone: 'neutral',
      basis: `vs ${signedMoney(money, num(data.netNewMrr?.comparison))} previous ${period}`,
      series: series(data.netNewMrr),
    },
    {
      id: 'usage-revenue',
      label: 'Usage revenue',
      value: money(num(data.usageRevenue?.value)),
      change: relativeChange(data.usageRevenue, delta => signedMoney(money, delta)),
      tone: deltaTone(deltaOf(data.usageRevenue), 'higher_is_better'),
      basis: `vs previous ${period}`,
      series: series(data.usageRevenue),
    },
    {
      id: 'paying-customers',
      label: 'Paying customers',
      value: formatCount(num(data.payingCustomers?.value)),
      change: signed(deltaOf(data.payingCustomers), formatCount),
      tone: deltaTone(deltaOf(data.payingCustomers), 'higher_is_better'),
      basis: since,
      series: series(data.payingCustomers),
      href: 'customers',
    },
    {
      id: 'cash-collected',
      label: 'Cash collected',
      value: money(cash),
      change:
        invoiced > 0
          ? `${Math.round((cash / invoiced) * 100)}% of ${money(invoiced)} invoiced`
          : `${money(0)} invoiced`,
      tone: 'neutral',
      basis: `last ${period}`,
      series: series(data.cashCollected),
    },
    {
      id: 'overdue-ar',
      label: 'Overdue AR',
      value: money(num(data.overdue?.value)),
      change: `${signedMoney(money, overdueDelta)} · ${formatCount(overdueInvoices)} ${plural(overdueInvoices, 'invoice', 'invoices')}`,
      tone: deltaTone(overdueDelta, 'lower_is_better'),
      basis: since,
      series: series(data.overdue),
      href: 'invoices?overdue=1',
    },
  ]
}

const EMPTY_TILES: Tile[] = [
  'MRR',
  'Net new MRR',
  'Usage revenue',
  'Paying customers',
  'Cash collected',
  'Overdue AR',
].map((label): Tile => ({
  id: label,
  label,
  value: '—',
  change: '—',
  tone: 'neutral',
  basis: '',
  series: [],
}))

export const FigureTiles = ({ range }: { range: HomeRangeKey }) => {
  const { data, isLoading } = useHomeFigures(range)
  const tiles = data ? buildTiles(data, range) : EMPTY_TILES

  return (
    <section aria-label="Figures" className="grid grid-cols-2 gap-3 md:grid-cols-3 xl:grid-cols-6">
      {tiles.map(tile => (
        <FigureTile key={tile.id} tile={tile} loading={isLoading} />
      ))}
    </section>
  )
}

const FigureTile = ({ tile, loading }: { tile: Tile; loading: boolean }) => {
  const basePath = useBasePath()
  const drawn = tile.series.length > 1 && tile.series.some(value => value !== 0)

  const card = (
    <DashboardCard
      raised
      className={cn(
        'flex h-full min-w-0 flex-col gap-2 p-4',
        tile.href && 'transition-colors group-hover:border-foreground/20'
      )}
    >
      <DashboardCardTitle className="truncate leading-4">{tile.label}</DashboardCardTitle>
      {loading ? (
        <div className="flex flex-col gap-2">
          <Skeleton height="1.4rem" width="70%" />
          <Skeleton height="0.8rem" width="90%" />
          <Skeleton height="0.7rem" width="60%" />
        </div>
      ) : (
        <>
          <span className="truncate font-display text-[21px] leading-none tabular-nums">
            {tile.value}
          </span>
          <span className={cn('truncate text-xs tabular-nums', toneClass[tile.tone])}>
            {tile.change}
          </span>
          <span className="truncate text-[11px] text-muted-foreground">{tile.basis}</span>
        </>
      )}
      <div className="mt-auto text-muted-foreground">
        {drawn && !loading ? (
          <Sparkline values={tile.series} height={SPARK_HEIGHT} />
        ) : (
          <div style={{ height: SPARK_HEIGHT }} />
        )}
      </div>
    </DashboardCard>
  )

  if (!tile.href) return card
  return (
    <Link
      to={`${basePath}/${tile.href}`}
      className="group block rounded-[6px] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
    >
      {card}
    </Link>
  )
}
