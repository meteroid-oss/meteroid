import { Skeleton, cn } from '@md/ui'
import { ResponsiveBar } from '@nivo/bar'
import { useTooltip } from '@nivo/tooltip'
import { format } from 'date-fns'
import { useMemo, useState } from 'react'

import { ChartEmptyState } from '@/components/charts/ChartEmptyState'
import {
  BAR_RADIUS,
  CHART_GRID,
  CHART_TEXT,
  CHART_TEXT_SIZE,
  LINE_WIDTH,
  MAX_BAR_WIDTH,
  X_TICKS,
  Y_TICKS,
  axisBottom,
  axisLeft,
  chartMargin,
  chartTheme,
  chartTooltipClass,
  chartTooltipTitleClass,
} from '@/components/charts/chartTheme'
import { makeAxisFormatter } from '@/components/charts/format'
import { DashboardCard } from '@/features/dashboard/cards/DashboardCard'
import { dayRange, majorUnits, moneyFormatter, signedMoney } from '@/features/dashboard/home/format'
import { useHomeFigures } from '@/features/dashboard/home/range'
import { Switcher } from '@/features/plans/ladder/Switcher'
import { mapDateFromGrpc, mapDatev2 } from '@/lib/mapping'
import { HomeGrain } from '@/rpc/api/stats/v1/home_pb'

import type { Money } from '@/features/dashboard/home/format'
import type { HomeRangeKey } from '@/features/dashboard/home/range'
import type { HomeFiguresResponse } from '@/rpc/api/stats/v1/home_pb'
import type { BarCustomLayer, BarCustomLayerProps, BarLayer } from '@nivo/bar'

type View = 'mrr' | 'billed' | 'collected'

const VIEWS: { value: View; label: string }[] = [
  { value: 'mrr', label: 'MRR' },
  { value: 'billed', label: 'Billed' },
  { value: 'collected', label: 'Collected' },
]

const HEIGHT = 240
const MARGIN = chartMargin({ left: 52, right: 12 })

/** One bucket of the range, in minor units. */
interface Bucket {
  key: string
  date: Date
  mrr: number
  newBusiness: number
  expansion: number
  reactivation: number
  /** Negative or zero, as contraction and churn. */
  contraction: number
  churn: number
  billed: number
  collected: number
}

type Row = { bucket: string; up: number; down: number; value: number }

type BandScale = ((value: string) => number | undefined) & { bandwidth: () => number }
type LinearScale = (value: number) => number

const gained = (b: Bucket) => b.newBusiness + b.expansion + b.reactivation
const lost = (b: Bucket) => b.contraction + b.churn

const buildBuckets = (data: HomeFiguresResponse): Bucket[] =>
  data.buckets.map((message, i) => {
    const date = mapDateFromGrpc(message)
    const movements = data.mrrBuckets[i]
    const n = (value: bigint | undefined) => Number(value ?? 0n)
    return {
      key: mapDatev2(date),
      date,
      mrr: n(movements?.totalNetMrr),
      newBusiness: n(movements?.newBusiness?.value),
      expansion: n(movements?.expansion?.value),
      reactivation: n(movements?.reactivation?.value),
      contraction: -Math.abs(n(movements?.contraction?.value)),
      churn: -Math.abs(n(movements?.churn?.value)),
      billed: n(data.billed?.series[i]),
      collected: n(data.cashCollected?.series[i]),
    }
  })

const bucketTitle = (date: Date, grain: HomeGrain) =>
  grain === HomeGrain.MONTH
    ? format(date, 'MMMM yyyy')
    : grain === HomeGrain.WEEK
      ? `Week of ${format(date, 'MMM d, yyyy')}`
      : format(date, 'MMM d, yyyy')

const axisLabel = (date: Date, grain: HomeGrain) =>
  format(date, grain === HomeGrain.MONTH ? 'MMM' : 'MMM d')

/** Every bucket up to 7, else X_TICKS spread evenly, first and last included. */
const tickKeys = (keys: string[]) => {
  if (keys.length <= 7) return keys
  const picks = new Set(
    Array.from({ length: X_TICKS }, (_, i) => Math.round((i * (keys.length - 1)) / (X_TICKS - 1)))
  )
  return [...picks].map(i => keys[i])
}

/** A bar's outline, rounded at its data end only. */
const barPath = (w: number, h: number, up: boolean) => {
  const r = Math.max(0, Math.min(BAR_RADIUS, w / 2, h))
  return up
    ? `M0,${h}V${r}Q0,0 ${r},0H${w - r}Q${w},0 ${w},${r}V${h}Z`
    : `M0,0V${h - r}Q0,${h} ${r},${h}H${w - r}Q${w},${h} ${w},${h - r}V0Z`
}

export const RevenueCard = ({ range, className }: { range: HomeRangeKey; className?: string }) => {
  const [view, setView] = useState<View>('mrr')
  const query = useHomeFigures(range)
  const data = query.data

  const buckets = useMemo(() => (data ? buildBuckets(data) : []), [data])
  const currency = data?.currency ?? ''
  const grain = data?.grain ?? HomeGrain.DAY

  return (
    <DashboardCard className={cn('flex min-w-0 flex-col gap-3', className)}>
      <section aria-labelledby="home-revenue-title" className="flex min-w-0 flex-col gap-3">
        <div className="flex flex-wrap items-center gap-3">
          <h2 id="home-revenue-title" className="flex-1 text-sm font-medium">
            Revenue
          </h2>
          <Switcher
            value={view}
            items={VIEWS}
            onChange={setView}
            label="Revenue measure"
            size="sm"
          />
        </div>
        <div style={{ height: HEIGHT }}>
          {query.isLoading ? (
            <Skeleton height="100%" width="100%" />
          ) : (
            <RevenueChart
              view={view}
              buckets={buckets}
              currency={currency}
              grain={grain}
              error={query.isError}
              onRetry={() => query.refetch()}
            />
          )}
        </div>
      </section>
    </DashboardCard>
  )
}

const RevenueChart = ({
  view,
  buckets,
  currency,
  grain,
  error,
  onRetry,
}: {
  view: View
  buckets: Bucket[]
  currency: string
  grain: HomeGrain
  error: boolean
  onRetry: () => void
}) => {
  const money = useMemo(() => moneyFormatter(currency), [currency])
  const axisFmt = useMemo(
    () => (currency ? makeAxisFormatter('currency', currency) : (v: number) => String(v)),
    [currency]
  )
  const major = (minor: number) => majorUnits(currency, minor)

  const rows: Row[] = buckets.map(b => ({
    bucket: b.key,
    up: major(gained(b)),
    down: major(lost(b)),
    value: major(view === 'billed' ? b.billed : b.collected),
  }))

  const empty =
    buckets.length === 0 ||
    (view === 'mrr'
      ? buckets.every(b => b.mrr === 0 && gained(b) === 0 && lost(b) === 0)
      : buckets.every(b => (view === 'billed' ? b.billed : b.collected) === 0))

  if (error || empty) {
    return (
      <ChartEmptyState
        error={error}
        onRetry={onRetry}
        title={
          view === 'mrr' ? 'No MRR' : view === 'billed' ? 'Nothing billed' : 'Nothing collected'
        }
      />
    )
  }

  // Movements keep to the lower part of the plot, under the MRR line's own scale.
  const reach = Math.max(1, ...rows.map(r => Math.max(r.up, -r.down)))
  const valueScale =
    view === 'mrr'
      ? { type: 'linear' as const, min: -reach, max: reach * 3 }
      : { type: 'linear' as const, min: 'auto' as const, max: 'auto' as const, nice: true }

  const dates = new Map(buckets.map(b => [b.key, b.date]))
  const first = buckets[0]
  const last = buckets[buckets.length - 1]
  const total = buckets.reduce((sum, b) => sum + (view === 'billed' ? b.billed : b.collected), 0)
  const summary =
    view === 'mrr'
      ? `MRR ${money(first.mrr)} on ${format(first.date, 'MMM d')}, ${money(last.mrr)} on ${format(last.date, 'MMM d')}`
      : `${view === 'billed' ? 'Billed' : 'Collected'} ${money(total)}, ${dayRange(first.date, last.date)}`

  const bars: BarCustomLayer<Row> = props => <BarsLayer {...props} rows={rows} view={view} />
  const line: BarCustomLayer<Row> = props => (
    <MrrLineLayer {...props} buckets={buckets} axisFmt={axisFmt} major={major} />
  )
  const hover: BarCustomLayer<Row> = props => (
    <HoverLayer {...props} buckets={buckets} view={view} money={money} grain={grain} />
  )
  const layers: BarLayer<Row>[] =
    view === 'mrr' ? ['grid', 'axes', bars, line, hover] : ['grid', 'axes', bars, hover]

  return (
    <>
      <p className="sr-only">{summary}</p>
      <div aria-hidden className="h-full">
        <ResponsiveBar
          data={rows}
          keys={view === 'mrr' ? ['up', 'down'] : ['value']}
          indexBy="bucket"
          groupMode="stacked"
          animate={false}
          theme={chartTheme}
          margin={MARGIN}
          padding={0.3}
          enableLabel={false}
          enableGridX={false}
          enableGridY={view !== 'mrr'}
          gridYValues={Y_TICKS}
          valueScale={valueScale}
          axisBottom={{
            ...axisBottom,
            tickValues: tickKeys(buckets.map(b => b.key)),
            format: (key: string) => {
              const date = dates.get(String(key))
              return date ? axisLabel(date, grain) : ''
            },
          }}
          axisLeft={
            view === 'mrr' ? null : { ...axisLeft, format: (v: number) => axisFmt(Number(v)) }
          }
          layers={layers}
        />
      </div>
    </>
  )
}

const BarsLayer = ({
  xScale,
  yScale,
  rows,
  view,
}: BarCustomLayerProps<Row> & { rows: Row[]; view: View }) => {
  const band = xScale as unknown as BandScale
  const y = yScale as unknown as LinearScale
  const width = Math.min(band.bandwidth(), MAX_BAR_WIDTH)
  const offset = (band.bandwidth() - width) / 2
  const zero = y(0)
  return (
    <g>
      {rows.map(row => {
        const x = (band(row.bucket) ?? 0) + offset
        return view === 'mrr' ? (
          <g key={row.bucket} transform={`translate(${x},0)`}>
            <BarShape from={zero} to={y(row.up)} width={width} className="fill-success/50" />
            <BarShape from={zero} to={y(row.down)} width={width} className="fill-destructive/50" />
          </g>
        ) : (
          <g key={row.bucket} transform={`translate(${x},0)`}>
            <BarShape from={zero} to={y(row.value)} width={width} className="fill-brand/70" />
          </g>
        )
      })}
    </g>
  )
}

const BarShape = ({
  from,
  to,
  width,
  className,
}: {
  from: number
  to: number
  width: number
  className: string
}) => {
  const h = Math.abs(to - from)
  if (h < 0.5) return null
  return (
    <path
      transform={`translate(0,${Math.min(from, to)})`}
      d={barPath(width, h, to < from)}
      className={className}
    />
  )
}

const MrrLineLayer = ({
  xScale,
  innerWidth,
  innerHeight,
  buckets,
  axisFmt,
  major,
}: BarCustomLayerProps<Row> & {
  buckets: Bucket[]
  axisFmt: (value: number) => string
  major: (minor: number) => number
}) => {
  const band = xScale as unknown as BandScale
  const values = buckets.map(b => major(b.mrr))
  const lo = Math.min(...values)
  const hi = Math.max(...values)
  const pad = (hi - lo) * 0.1 || Math.abs(hi) * 0.1 || 1
  const [min, max] = [lo - pad, hi + pad]
  // The line keeps to the upper part of the plot, above most of the movement bars.
  const top = innerHeight * 0.04
  const height = innerHeight * 0.62
  const y = (value: number) => top + (1 - (value - min) / (max - min)) * height
  const x = (key: string) => (band(key) ?? 0) + band.bandwidth() / 2
  const ticks = [max, (min + max) / 2, min]
  const path = buckets.map((b, i) => `${i === 0 ? 'M' : 'L'}${x(b.key)},${y(values[i])}`).join('')

  return (
    <g>
      {ticks.map(tick => (
        <g key={tick} transform={`translate(0,${y(tick)})`}>
          <line x2={innerWidth} style={{ stroke: CHART_GRID }} />
          <text
            x={-8}
            textAnchor="end"
            dominantBaseline="middle"
            style={{
              fill: CHART_TEXT,
              fontSize: CHART_TEXT_SIZE,
              fontVariantNumeric: 'tabular-nums',
            }}
          >
            {axisFmt(tick)}
          </text>
        </g>
      ))}
      <path
        d={path}
        fill="none"
        className="stroke-brand"
        strokeWidth={LINE_WIDTH}
        strokeLinejoin="round"
        strokeLinecap="round"
      />
    </g>
  )
}

const HoverLayer = ({
  xScale,
  innerHeight,
  innerWidth,
  buckets,
  view,
  money,
  grain,
}: BarCustomLayerProps<Row> & {
  buckets: Bucket[]
  view: View
  money: Money
  grain: HomeGrain
}) => {
  const { showTooltipFromEvent, hideTooltip } = useTooltip()
  const [hovered, setHovered] = useState<string | null>(null)
  const band = xScale as unknown as BandScale
  const step =
    buckets.length > 1 ? (band(buckets[1].key) ?? 0) - (band(buckets[0].key) ?? 0) : innerWidth

  return (
    <g>
      {buckets.map(bucket => {
        const center = (band(bucket.key) ?? 0) + band.bandwidth() / 2
        const tip = <BucketTooltip bucket={bucket} view={view} money={money} grain={grain} />
        const onHover = (e: React.MouseEvent) => {
          setHovered(bucket.key)
          showTooltipFromEvent(tip, e)
        }
        return (
          <rect
            key={bucket.key}
            x={center - step / 2}
            width={step}
            height={innerHeight}
            className={hovered === bucket.key ? 'fill-muted-foreground/10' : 'fill-transparent'}
            onMouseEnter={onHover}
            onMouseMove={onHover}
            onMouseLeave={() => {
              setHovered(null)
              hideTooltip()
            }}
          />
        )
      })}
    </g>
  )
}

const BucketTooltip = ({
  bucket,
  view,
  money,
  grain,
}: {
  bucket: Bucket
  view: View
  money: Money
  grain: HomeGrain
}) => (
  <div className={cn(chartTooltipClass, 'min-w-[180px]')}>
    <div className={chartTooltipTitleClass}>{bucketTitle(bucket.date, grain)}</div>
    {view === 'mrr' ? (
      <div className="flex flex-col gap-1 tabular-nums">
        <TooltipLine label="MRR" value={money(bucket.mrr)} strong />
        <Movement label="New" value={bucket.newBusiness} money={money} />
        <Movement label="Expansion" value={bucket.expansion} money={money} />
        <Movement label="Reactivation" value={bucket.reactivation} money={money} />
        <Movement label="Contraction" value={bucket.contraction} money={money} />
        <Movement label="Churn" value={bucket.churn} money={money} />
      </div>
    ) : (
      <TooltipLine
        label={view === 'billed' ? 'Billed' : 'Collected'}
        value={money(view === 'billed' ? bucket.billed : bucket.collected)}
        strong
      />
    )}
  </div>
)

const Movement = ({ label, value, money }: { label: string; value: number; money: Money }) => (
  <TooltipLine
    label={label}
    value={signedMoney(money, value)}
    className={
      value > 0 ? 'text-success' : value < 0 ? 'text-destructive' : 'text-muted-foreground'
    }
  />
)

const TooltipLine = ({
  label,
  value,
  strong,
  className,
}: {
  label: string
  value: string
  strong?: boolean
  className?: string
}) => (
  <div className={cn('flex items-center justify-between gap-4 tabular-nums', className)}>
    <span>{label}</span>
    <span className={cn(strong && 'font-medium')}>{value}</span>
  </div>
)
