import {
  PeriodControl,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  Skeleton,
  cn,
} from '@md/ui'
import { keepPreviousData } from '@tanstack/react-query'
import { differenceInCalendarDays, format, subDays } from 'date-fns'
import { useId, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { Link } from 'react-router'

import { ChartEmptyState } from '@/components/charts/ChartEmptyState'
import {
  CHART_GRID,
  CHART_TEXT,
  CHART_TEXT_SIZE,
  chartTooltipClass,
  chartTooltipTitleClass,
} from '@/components/charts/chartTheme'
import { makeAxisFormatter } from '@/components/charts/format'
import { Slot } from '@/edition'
import { CustomerAvatar } from '@/features/customers/CustomerAvatar'
import { LoadError } from '@/features/dashboard/home/LoadError'
import {
  dayRange,
  formatCompactCount,
  formatCount,
  majorUnits,
  moneyFormatter,
  signed,
  signedMoney,
  signedPercent,
  toDate,
} from '@/features/dashboard/home/format'
import {
  CHART_COLOR,
  HAIR,
  HAIR_STRONG,
  HOME_BOX,
  SECTION_HEAD,
  SECTION_TITLE,
  changeTone,
} from '@/features/dashboard/home/homeStyles'
import { HOME_RANGES, HOME_RANGE_PROTO, useHomeFigures } from '@/features/dashboard/home/range'
import { useBasePath } from '@/hooks/useBasePath'
import { useQuery } from '@/lib/connectrpc'
import { mapDateFromGrpc } from '@/lib/mapping'
import { HomeGrain, HomeMoveReason } from '@/rpc/api/stats/v1/home_pb'
import {
  homeMovers,
  totalMrrChart,
  totalRevenueChart,
} from '@/rpc/api/stats/v1/stats-StatsService_connectquery'

import type { Money } from '@/features/dashboard/home/format'
import type { HomeRangeKey } from '@/features/dashboard/home/range'
import type { HomeFigure, HomeFiguresResponse, HomeMover } from '@/rpc/api/stats/v1/home_pb'

/** What the chart shows: MRR or Billed from its select, or a figure of the bar clicked. */
type Metric = 'mrr' | 'billed' | 'usage' | 'cash' | 'customers'

const METRIC_LABEL: Record<Metric, string> = {
  mrr: 'MRR',
  billed: 'Billed',
  usage: 'Usage revenue',
  cash: 'Cash collected',
  customers: 'Paying customers',
}

const RANGE_OPTIONS = HOME_RANGES.map(value => ({ value, label: value }))

// Biggest moves' column and the bar's last figure over it are both 340px: their dividers line up.
const CHART_HEIGHT = 240
const MOVERS = 10

/**
 * Overview: one period control (the range and its dates) driving a bar of three figures, and the
 * MRR card: the chart against the previous period, its five movements, Biggest moves beside it.
 */
export const OverviewSection = ({
  range,
  onRangeChange,
  chart = true,
  aside = true,
}: {
  range: HomeRangeKey
  onRangeChange: (range: HomeRangeKey) => void
  /** The MRR card under the figures (not for Express). */
  chart?: boolean
  /** The edition's addition beside the period (a target). */
  aside?: boolean
}) => {
  const query = useHomeFigures(range)
  const data = query.data
  const [metric, setMetric] = useState<Metric>('mrr')
  const from = toDate(data?.from)
  const to = toDate(data?.to)

  return (
    <section aria-labelledby="home-overview" className="flex flex-col gap-4">
      <div className={SECTION_HEAD}>
        <h2 id="home-overview" className={SECTION_TITLE}>
          Overview
        </h2>
        <div className="flex flex-wrap items-center gap-3">
          <PeriodControl
            value={range}
            options={RANGE_OPTIONS}
            onChange={onRangeChange}
            label="Period of the figures, the chart and Biggest moves"
            dates={from && to ? dayRange(from, to) : undefined}
          />
        </div>
      </div>
      {query.isError ? (
        <div className={HOME_BOX}>
          <LoadError onRetry={() => query.refetch()} className="px-4 py-3" />
        </div>
      ) : (
        <>
          <FigureStrip data={data} metric={metric} onSelect={setMetric} />
          {chart && (
            <MrrCard
              data={data}
              loading={query.isLoading}
              range={range}
              metric={metric}
              onMetric={setMetric}
            />
          )}
          {/* The edition's own card (this month's target), under the chart. */}
          {aside && <Slot name="home.rangeAside" />}
        </>
      )}
    </section>
  )
}

// --- The bar of three figures ---

const ratio = (figure: HomeFigure | undefined) => {
  if (!figure || figure.comparison === 0n) return undefined
  return (Number(figure.value) - Number(figure.comparison)) / Math.abs(Number(figure.comparison))
}

const FigureStrip = ({
  data,
  metric,
  onSelect,
}: {
  data?: HomeFiguresResponse
  metric: Metric
  onSelect: (metric: Metric) => void
}) => {
  const money = moneyFormatter(data?.currency ?? '')
  const usage = data?.usageRevenue
  const cash = data?.cashCollected
  const invoiced = data?.invoiced
  const customers = data?.payingCustomers
  const usageChange = ratio(usage)
  const customersChange = customers
    ? Number(customers.value) - Number(customers.comparison)
    : undefined
  const share =
    cash && invoiced && invoiced.value > 0n
      ? Math.round((Number(cash.value) / Number(invoiced.value)) * 100)
      : undefined

  const figures: {
    id: Metric
    label: string
    value?: string
    change?: { text: string; tone: string }
    note: string
  }[] = [
    {
      id: 'usage',
      label: 'Usage revenue',
      value: usage && money(usage.value),
      change:
        usageChange !== undefined
          ? { text: signedPercent(usageChange), tone: changeTone(usageChange) }
          : undefined,
      note: ' vs the previous period',
    },
    {
      id: 'cash',
      label: 'Cash collected',
      value: cash && money(cash.value),
      change: share !== undefined ? { text: `${share}%`, tone: '' } : undefined,
      note: invoiced ? ` of ${money(invoiced.value)} invoiced` : '',
    },
    {
      id: 'customers',
      label: 'Paying customers',
      value: customers && formatCount(customers.value),
      change:
        customersChange !== undefined
          ? { text: signed(customersChange, formatCount), tone: changeTone(customersChange) }
          : undefined,
      note: ' vs the previous period',
    },
  ]

  return (
    <div
      className={cn(
        HOME_BOX,
        'grid grid-cols-1 md:grid-cols-3',
        'lg:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_340px]'
      )}
    >
      {figures.map((figure, i) => {
        const selected = metric === figure.id
        return (
          <button
            key={figure.id}
            type="button"
            aria-pressed={selected}
            onClick={() => onSelect(selected ? 'mrr' : figure.id)}
            className={cn(
              'flex min-w-0 flex-col gap-0.5 px-6 pb-[18px] pt-4 text-left transition-colors hover:bg-foreground/[0.04] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring',
              selected && 'bg-foreground/[0.04]',
              i > 0 && cn('border-t-[0.5px] md:border-l-[0.5px] md:border-t-0', HAIR_STRONG)
            )}
          >
            <span className="text-[13px] text-muted-foreground">{figure.label}</span>
            {figure.value === undefined ? (
              <Skeleton height={28} width={96} />
            ) : (
              <span className="font-display text-[22px] font-medium leading-8 tracking-[-0.01em] tabular-nums">
                {figure.value}
              </span>
            )}
            <span className="truncate text-[13px] text-muted-foreground">
              {figure.change && (
                <span className={cn('tabular-nums', figure.change.tone)}>{figure.change.text}</span>
              )}
              {figure.change && figure.note}
            </span>
          </button>
        )
      })}
    </div>
  )
}

// --- The MRR card ---

/** One bucket: its first day, the day it ends (included), and its value in minor units. */
interface Point {
  date: Date
  end: Date
  value: number
  previous?: number
}

const figureOf = (data: HomeFiguresResponse, metric: Metric): HomeFigure | undefined =>
  metric === 'mrr'
    ? data.mrr
    : metric === 'billed'
      ? data.billed
      : metric === 'usage'
        ? data.usageRevenue
        : metric === 'cash'
          ? data.cashCollected
          : data.payingCustomers

const seriesOf = (data: HomeFiguresResponse, metric: Metric): number[] =>
  metric === 'mrr'
    ? data.mrrBuckets.map(b => Number(b.totalNetMrr))
    : (figureOf(data, metric)?.series ?? []).map(Number)

const dayKey = (date: Date) => format(date, 'yyyy-MM-dd')
const MrrCard = ({
  data,
  loading,
  range,
  metric,
  onMetric,
}: {
  data?: HomeFiguresResponse
  loading: boolean
  range: HomeRangeKey
  metric: Metric
  onMetric: (metric: Metric) => void
}) => {
  const currency = data?.currency ?? ''
  const money = useMemo(() => moneyFormatter(currency), [currency])
  const counts = metric === 'customers'
  const from = toDate(data?.from)
  const to = toDate(data?.to)
  const previousFrom = toDate(data?.previousFrom)
  const previousTo = toDate(data?.previousTo)

  // The previous period: MRR and Billed only, from the charts that take any dates.
  const withPrevious = (metric === 'mrr' || metric === 'billed') && !!data?.previousFrom
  const previousRequest =
    data?.previousFrom && data.previousTo
      ? { startDate: data.previousFrom, endDate: data.previousTo, plansId: [] }
      : undefined
  const previousMrr = useQuery(totalMrrChart, previousRequest ?? {}, {
    enabled: withPrevious && metric === 'mrr' && !!previousRequest,
    placeholderData: keepPreviousData,
  }).data
  const previousBilled = useQuery(totalRevenueChart, previousRequest ?? {}, {
    enabled: withPrevious && metric === 'billed' && !!previousRequest,
    placeholderData: keepPreviousData,
  }).data

  const points: Point[] = useMemo(() => {
    if (!data || !to) return []
    const values = seriesOf(data, metric)
    const starts = data.buckets.map(mapDateFromGrpc)
    const offset = from && previousFrom ? differenceInCalendarDays(from, previousFrom) : 0
    // The previous period by day: MRR at each day's end, or what was billed that day.
    const byDay = new Map<string, number>()
    if (metric === 'mrr' && previousMrr) {
      for (const series of previousMrr.series)
        for (const point of series.data)
          byDay.set(point.x, (byDay.get(point.x) ?? 0) + Number(point.data?.totalNetMrr ?? 0n))
    }
    if (metric === 'billed' && previousBilled) {
      for (const series of previousBilled.series)
        for (const point of series.data)
          byDay.set(point.x, (byDay.get(point.x) ?? 0) + Number(point.dailyRevenue))
    }
    const days = [...byDay.keys()].sort()
    const levelOn = (day: Date) => {
      const key = dayKey(day)
      let found: number | undefined
      for (const d of days) {
        if (d > key) break
        found = byDay.get(d)
      }
      return found
    }
    const flowBetween = (start: Date, end: Date) => {
      const a = dayKey(start)
      const b = dayKey(end)
      let sum = 0
      let any = false
      for (const d of days) {
        if (d < a) continue
        if (d > b) break
        sum += byDay.get(d) ?? 0
        any = true
      }
      return any ? sum : undefined
    }
    return starts.map((date, i) => {
      const end = i + 1 < starts.length ? subDays(starts[i + 1], 1) : to
      const previous =
        byDay.size === 0
          ? undefined
          : metric === 'mrr'
            ? levelOn(subDays(end, offset))
            : flowBetween(subDays(date, offset), subDays(end, offset))
      return { date, end, value: values[i] ?? 0, previous }
    })
  }, [data, metric, from, to, previousFrom, previousMrr, previousBilled])

  const figure = data ? figureOf(data, metric) : undefined
  const value = figure ? Number(figure.value) : 0
  const change = figure ? value - Number(figure.comparison) : 0
  const pct =
    figure && figure.comparison !== 0n ? change / Math.abs(Number(figure.comparison)) : undefined
  const format = (minor: number) => (counts ? formatCount(minor) : money(minor))
  const showPrevious = withPrevious && points.some(p => p.previous !== undefined)

  const breakdown = data?.netNewBreakdown
  const movements: [string, number][] = breakdown
    ? [
        ['New', Number(breakdown.newBusiness?.value ?? 0n)],
        ['Expansion', Number(breakdown.expansion?.value ?? 0n)],
        ['Reactivation', Number(breakdown.reactivation?.value ?? 0n)],
        ['Contraction', -Math.abs(Number(breakdown.contraction?.value ?? 0n))],
        ['Churn', -Math.abs(Number(breakdown.churn?.value ?? 0n))],
      ]
    : []

  return (
    <div className={cn(HOME_BOX, 'grid grid-cols-1 lg:grid-cols-[minmax(0,1fr)_340px]')}>
      <div className="min-w-0">
        <div className="px-6 pt-5">
          <div className="flex flex-wrap items-start justify-between gap-4">
            <div className="flex min-w-0 flex-col">
              <Select value={metric} onValueChange={next => onMetric(next as Metric)}>
                <SelectTrigger
                  chevron="single"
                  aria-label="What the chart shows"
                  className="h-6 w-fit gap-1 border-0 bg-transparent p-0 text-[13px] font-medium text-muted-foreground shadow-none hover:text-foreground focus:ring-0 [&_svg]:!size-3"
                >
                  {METRIC_LABEL[metric]}
                </SelectTrigger>
                <SelectContent align="start">
                  <SelectItem value="mrr">MRR</SelectItem>
                  <SelectItem value="billed">Billed</SelectItem>
                  {metric !== 'mrr' && metric !== 'billed' && (
                    <SelectItem value={metric}>{METRIC_LABEL[metric]}</SelectItem>
                  )}
                </SelectContent>
              </Select>
              {loading || !figure ? (
                <Skeleton height={34} width={140} className="my-1" />
              ) : (
                <span className="mb-0.5 mt-1 font-display text-[28px] font-medium leading-9 tracking-[-0.01em] tabular-nums">
                  {format(value)}
                </span>
              )}
              {figure && (
                <span className="text-[13px] text-muted-foreground">
                  <span className={cn('tabular-nums', changeTone(change))}>
                    {counts ? signed(change, formatCount) : signedMoney(money, change)}
                    {pct !== undefined && ` (${signedPercent(pct)})`}
                  </span>{' '}
                  vs the previous period
                </span>
              )}
            </div>
            {from && to && (
              <div className="flex gap-4 whitespace-nowrap text-xs text-muted-foreground">
                <span className="inline-flex items-center gap-1.5">
                  <i
                    aria-hidden
                    className={cn('inline-block w-3.5 border-t-2 border-current', CHART_COLOR)}
                  />
                  {dayRange(from, to)}
                </span>
                {showPrevious && previousFrom && previousTo && (
                  <span className="inline-flex items-center gap-1.5">
                    <i
                      aria-hidden
                      className="inline-block w-3.5 border-t-[1.5px] border-dashed border-faint-foreground"
                    />
                    {dayRange(previousFrom, previousTo)}
                  </span>
                )}
              </div>
            )}
          </div>
          <div className="mt-3" style={{ height: CHART_HEIGHT }}>
            {loading ? (
              <Skeleton height="100%" width="100%" />
            ) : points.length === 0 || points.every(p => p.value === 0) ? (
              <ChartEmptyState title={`No ${METRIC_LABEL[metric].toLowerCase()}`} />
            ) : (
              <LineChart
                points={points}
                showPrevious={showPrevious}
                grain={data?.grain ?? HomeGrain.DAY}
                offset={from && previousFrom ? differenceInCalendarDays(from, previousFrom) : 0}
                currency={counts ? '' : currency}
                format={format}
                label={METRIC_LABEL[metric]}
              />
            )}
          </div>
        </div>
        {/* The movements behind the MRR's change, as neutral figures: their label says which way. */}
        {metric === 'mrr' && movements.length > 0 && (
          <div className={cn('mt-2 grid grid-cols-1 border-t-[0.5px] sm:grid-cols-5', HAIR)}>
            {movements.map(([label, amount], i) => (
              <div
                key={label}
                className={cn(
                  'flex items-baseline justify-between px-6 py-2 sm:block sm:px-5 sm:pb-[18px] sm:pt-4 sm:first:pl-6',
                  i > 0 && cn('sm:border-l-[0.5px]', HAIR)
                )}
              >
                <div className="text-[13px] text-muted-foreground">{label}</div>
                <div className="text-[13px] font-medium tabular-nums sm:mt-0.5 sm:text-[15px]">
                  {signedMoney(money, amount)}
                </div>
              </div>
            ))}
          </div>
        )}
        {metric !== 'mrr' && <div className="h-5" />}
      </div>
      <BiggestMoves range={range} />
    </div>
  )
}

// --- The chart ---

const MARGIN = { left: 52, right: 12, top: 12, bottom: 26 }

/** Round tick values over [min, max]: about `count` of them, on a 1, 2, 2.5 or 5 step. */
const niceTicks = (min: number, max: number, count = 4) => {
  if (max === min) return [min]
  const raw = (max - min) / count
  const power = 10 ** Math.floor(Math.log10(raw))
  const step = [1, 2, 2.5, 5, 10].map(m => m * power).find(s => s >= raw) ?? raw
  const start = Math.floor(min / step) * step
  const ticks: number[] = []
  for (let v = start; v <= max + step / 2; v += step) ticks.push(v)
  return ticks
}

const bucketTitle = (date: Date, grain: HomeGrain) =>
  grain === HomeGrain.MONTH
    ? format(date, 'MMMM yyyy')
    : grain === HomeGrain.WEEK
      ? `Week of ${format(date, 'MMM d')}`
      : format(date, 'MMM d, yyyy')

const LineChart = ({
  points,
  showPrevious,
  grain,
  offset,
  currency,
  format: formatValue,
  label,
}: {
  points: Point[]
  showPrevious: boolean
  grain: HomeGrain
  /** Days from the previous period to the current one. */
  offset: number
  /** Empty for a count. */
  currency: string
  format: (value: number) => string
  label: string
}) => {
  const ref = useRef<HTMLDivElement>(null)
  const gradientId = `home-chart-${useId().replace(/:/g, '')}`
  const [width, setWidth] = useState(0)
  const [hover, setHover] = useState<number>()
  useLayoutEffect(() => {
    const element = ref.current
    if (!element) return
    const observer = new ResizeObserver(([entry]) => setWidth(entry.contentRect.width))
    observer.observe(element)
    return () => observer.disconnect()
  }, [])

  const axis = useMemo(
    () => (currency ? makeAxisFormatter('currency', currency) : formatCompactCount),
    [currency]
  )
  const major = (minor: number) => (currency ? majorUnits(currency, minor) : minor)

  const all = points.flatMap(p =>
    showPrevious && p.previous !== undefined ? [p.value, p.previous] : [p.value]
  )
  const lo = Math.min(...all)
  const hi = Math.max(...all)
  const pad = (hi - lo) * 0.1 || Math.abs(hi) * 0.1 || 1
  const ticks = niceTicks(major(Math.max(0, lo - pad)), major(hi + pad))
  const yMin = ticks[0]
  const yMax = ticks[ticks.length - 1]

  const H = CHART_HEIGHT
  const iw = Math.max(0, width - MARGIN.left - MARGIN.right)
  const ih = H - MARGIN.top - MARGIN.bottom
  const x = (i: number) =>
    MARGIN.left + (points.length === 1 ? iw / 2 : (i / (points.length - 1)) * iw)
  const y = (minor: number) => MARGIN.top + ih - ((major(minor) - yMin) / (yMax - yMin || 1)) * ih
  const path = (values: (number | undefined)[]) =>
    values
      .map((v, i) => (v === undefined ? null : `${x(i).toFixed(1)},${y(v).toFixed(1)}`))
      .filter(Boolean)
      .join(' ')

  const labels = useMemo(() => {
    const n = points.length
    const count = Math.min(n, width < 520 ? 3 : 5)
    if (count <= 1) return [0]
    return [
      ...new Set(Array.from({ length: count }, (_, k) => Math.round((k * (n - 1)) / (count - 1)))),
    ]
  }, [points.length, width])

  const onMove = (event: React.PointerEvent<SVGSVGElement>) => {
    const box = event.currentTarget.getBoundingClientRect()
    const i = Math.round(
      ((event.clientX - box.left - MARGIN.left) / (iw || 1)) * (points.length - 1)
    )
    setHover(Math.max(0, Math.min(points.length - 1, i)))
  }

  const hovered = hover !== undefined ? points[hover] : undefined
  const tipLeft = hovered && hover !== undefined ? x(hover) : 0
  const TIP = 196

  return (
    <div ref={ref} className="relative h-full">
      <p className="sr-only">
        {`${label}: ${formatValue(points[0].value)} on ${format(points[0].date, 'MMM d')}, ${formatValue(points[points.length - 1].value)} on ${format(points[points.length - 1].end, 'MMM d')}`}
      </p>
      {width > 0 && (
        <svg
          aria-hidden
          width={width}
          height={H}
          className="block"
          onPointerMove={onMove}
          onPointerLeave={() => setHover(undefined)}
        >
          {ticks.map(t => {
            const ty = MARGIN.top + ih - ((t - yMin) / (yMax - yMin || 1)) * ih
            return (
              <g key={t}>
                <line
                  x1={MARGIN.left}
                  x2={width - MARGIN.right}
                  y1={ty}
                  y2={ty}
                  stroke={CHART_GRID}
                />
                <text
                  x={MARGIN.left - 8}
                  y={ty + 4}
                  textAnchor="end"
                  fontSize={CHART_TEXT_SIZE}
                  fill={CHART_TEXT}
                >
                  {axis(t)}
                </text>
              </g>
            )
          })}
          {labels.map((i, k) => (
            <text
              key={i}
              x={x(i)}
              y={H - 6}
              textAnchor={k === 0 ? 'start' : k === labels.length - 1 ? 'end' : 'middle'}
              fontSize={CHART_TEXT_SIZE}
              fill={CHART_TEXT}
            >
              {format(points[i].date, grain === HomeGrain.MONTH ? 'MMM' : 'MMM d')}
            </text>
          ))}
          <defs>
            <linearGradient id={gradientId} x1="0" y1="0" x2="0" y2="1" className={CHART_COLOR}>
              <stop offset="0" stopColor="currentColor" stopOpacity="0.14" />
              <stop offset="1" stopColor="currentColor" stopOpacity="0" />
            </linearGradient>
          </defs>
          <polygon
            points={`${x(0).toFixed(1)},${MARGIN.top + ih} ${path(points.map(p => p.value))} ${x(points.length - 1).toFixed(1)},${MARGIN.top + ih}`}
            fill={`url(#${gradientId})`}
            className={CHART_COLOR}
          />
          {showPrevious && (
            <polyline
              points={path(points.map(p => p.previous))}
              fill="none"
              className="stroke-faint-foreground"
              strokeWidth={1.5}
              strokeDasharray="4 4"
            />
          )}
          <polyline
            points={path(points.map(p => p.value))}
            fill="none"
            className={cn('stroke-current', CHART_COLOR)}
            strokeWidth={2}
            strokeLinejoin="round"
            strokeLinecap="round"
          />
          {hovered && hover !== undefined ? (
            <g>
              <line
                x1={x(hover)}
                x2={x(hover)}
                y1={MARGIN.top}
                y2={MARGIN.top + ih}
                className="stroke-foreground/15"
              />
              {showPrevious && hovered.previous !== undefined && (
                <circle
                  cx={x(hover)}
                  cy={y(hovered.previous)}
                  r={3}
                  className="fill-faint-foreground"
                />
              )}
              <circle
                cx={x(hover)}
                cy={y(hovered.value)}
                r={4}
                className={cn('fill-current stroke-card', CHART_COLOR)}
                strokeWidth={1.5}
              />
            </g>
          ) : (
            <circle
              cx={x(points.length - 1)}
              cy={y(points[points.length - 1].value)}
              r={3}
              className={cn('fill-current', CHART_COLOR)}
            />
          )}
        </svg>
      )}
      {hovered && hover !== undefined && (
        <div
          className={cn(chartTooltipClass, 'absolute top-0 z-10')}
          style={{
            width: TIP,
            left: Math.max(0, tipLeft + 14 + TIP > width ? tipLeft - 14 - TIP : tipLeft + 14),
          }}
        >
          <div className={chartTooltipTitleClass}>{label}</div>
          <div className="flex items-center justify-between gap-3 leading-5">
            <span className="inline-flex items-center gap-1.5">
              <i
                aria-hidden
                className={cn('inline-block w-2.5 border-t-2 border-current', CHART_COLOR)}
              />
              {bucketTitle(hovered.date, grain)}
            </span>
            <span className="font-medium tabular-nums">{formatValue(hovered.value)}</span>
          </div>
          {showPrevious && hovered.previous !== undefined && (
            <div className="flex items-center justify-between gap-3 leading-5">
              <span className="inline-flex items-center gap-1.5">
                <i
                  aria-hidden
                  className="inline-block w-2.5 border-t-[1.5px] border-dashed border-faint-foreground"
                />
                {bucketTitle(subDays(hovered.date, offset), grain)}
              </span>
              <span className="tabular-nums text-muted-foreground">
                {formatValue(hovered.previous)}
              </span>
            </div>
          )}
        </div>
      )}
    </div>
  )
}

// --- Biggest moves ---

const reasonLabel = ({ reason, planName }: HomeMover): string => {
  const plan = planName ? ` · ${planName}` : ''
  switch (reason) {
    case HomeMoveReason.NEW:
      return `New${plan}`
    case HomeMoveReason.REACTIVATION:
      return `Reactivated${plan}`
    case HomeMoveReason.UPGRADE:
      return planName ? `Upgrade to ${planName}` : 'Upgrade'
    case HomeMoveReason.DOWNGRADE:
      return planName ? `Downgrade to ${planName}` : 'Downgrade'
    case HomeMoveReason.EXPANSION:
      return `Expansion${plan}`
    case HomeMoveReason.CONTRACTION:
      return `Contraction${plan}`
    case HomeMoveReason.CHURN:
      return `Cancelled${plan}`
  }
}

/**
 * Who moved MRR most over the period, gains and losses together by the size of the change, so the
 * largest loss is never out of sight. Beside the chart, scrolling past its height.
 */
const BiggestMoves = ({ range }: { range: HomeRangeKey }) => {
  const query = useQuery(
    homeMovers,
    { range: HOME_RANGE_PROTO[range], limit: MOVERS },
    { placeholderData: keepPreviousData }
  )
  const data = query.data
  const movers = useMemo(
    () =>
      data
        ? [...data.gains, ...data.losses].sort(
            (a, b) => Math.abs(Number(b.change)) - Math.abs(Number(a.change))
          )
        : [],
    [data]
  )
  const money = moneyFormatter(data?.currency ?? '')

  return (
    <div
      className={cn(
        'relative min-w-0 border-t-[0.5px] lg:border-l-[0.5px] lg:border-t-0',
        HAIR_STRONG
      )}
    >
      <div className="flex flex-col lg:absolute lg:inset-0">
        <div className="flex items-baseline justify-between gap-3 px-6 pb-2 pt-5">
          <span className="text-[13px] font-medium">Biggest moves</span>
          <span className="text-xs text-muted-foreground">by MRR change</span>
        </div>
        <div className="max-h-[330px] min-h-0 flex-1 overflow-y-auto px-6 pb-2 lg:max-h-none">
          {query.isLoading ? (
            <Skeleton height={200} width="100%" />
          ) : query.isError ? (
            <LoadError onRetry={() => query.refetch()} className="py-2" />
          ) : movers.length === 0 ? (
            <p className="py-6 text-center text-[13px] text-muted-foreground">No MRR movements</p>
          ) : (
            <ul>
              {movers.map(mover => (
                <li key={mover.customerId} className={cn('border-b-[0.5px] last:border-b-0', HAIR)}>
                  <MoverRow mover={mover} money={money} />
                </li>
              ))}
            </ul>
          )}
        </div>
      </div>
    </div>
  )
}

const MoverRow = ({ mover, money }: { mover: HomeMover; money: Money }) => {
  const basePath = useBasePath()
  const change = Number(mover.change)
  return (
    <Link
      to={`${basePath}/customers/${mover.customerId}`}
      className="-mx-2 grid grid-cols-[minmax(0,1fr)_auto] items-center gap-3.5 rounded-[5px] px-2 py-3 transition-colors hover:bg-foreground/[0.04] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
    >
      <span className="flex min-w-0 flex-col gap-0.5">
        <span className="flex min-w-0 items-center gap-2">
          <CustomerAvatar name={mover.customerName} size="xs" />
          <span className="truncate text-[13px] font-medium">{mover.customerName}</span>
        </span>
        <span className="truncate pl-6 text-xs text-muted-foreground">{reasonLabel(mover)}</span>
      </span>
      <span className={cn('text-right text-[13px] tabular-nums', changeTone(change))}>
        {signedMoney(money, change)}
      </span>
    </Link>
  )
}
