import { cn } from '@md/ui'

import { Stat, StatStrip } from '@/components/StatStrip'
import { Sparkline } from '@/components/charts/Sparkline'
import { deltaTone, toneClass } from '@/components/charts/format'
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
  const basePath = useBasePath()
  const { data, isLoading } = useHomeFigures(range)
  const tiles = data ? buildTiles(data, range) : EMPTY_TILES

  return (
    <StatStrip label="Figures">
      {tiles.map(tile => (
        <Stat
          key={tile.id}
          label={tile.label}
          value={<span className="tabular-nums">{tile.value}</span>}
          hint={<FigureHint tile={tile} />}
          to={tile.href ? `${basePath}/${tile.href}` : undefined}
          loading={isLoading}
        />
      ))}
    </StatStrip>
  )
}

const FigureHint = ({ tile }: { tile: Tile }) => {
  const drawn = tile.series.length > 1 && tile.series.some(value => value !== 0)
  return (
    <span className="flex min-w-0 flex-col gap-0.5">
      <span className={cn('truncate tabular-nums', toneClass[tile.tone])}>{tile.change}</span>
      <span className="truncate">{tile.basis}</span>
      <span className="mt-1.5 block">
        {drawn ? (
          <Sparkline values={tile.series} height={SPARK_HEIGHT} />
        ) : (
          <span className="block" style={{ height: SPARK_HEIGHT }} />
        )}
      </span>
    </span>
  )
}
