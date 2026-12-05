import { cn } from '@md/ui'
import { format } from 'date-fns'
import { useLayoutEffect, useRef, useState } from 'react'

import { chartTooltipClass, chartTooltipTitleClass } from '@/components/charts/chartTheme'
import { dayRange, formatCount, plural, toDate } from '@/features/dashboard/home/format'
import { CHART_COLOR } from '@/features/dashboard/home/homeStyles'

import type { Money } from '@/features/dashboard/home/format'
import type { HomeOutlookResponse_Day } from '@/rpc/api/stats/v1/home_pb'

const AXIS = 18
const TIP = 180

/**
 * The fees invoiced each of the next 30 days: their total, and a bar per day filling the column in
 * the chart colour. Only the 1st of a month is named under its bar; hovering a day says its amount
 * and how many subscriptions it invoices.
 */
export const ScheduledInvoicing = ({
  days,
  total,
  money,
}: {
  days: HomeOutlookResponse_Day[]
  total: bigint
  money: Money
}) => {
  const ref = useRef<HTMLDivElement>(null)
  const [size, setSize] = useState({ width: 0, height: 0 })
  const [hover, setHover] = useState<number>()
  useLayoutEffect(() => {
    const element = ref.current
    if (!element) return
    const observer = new ResizeObserver(([entry]) =>
      setSize({ width: entry.contentRect.width, height: entry.contentRect.height })
    )
    observer.observe(element)
    return () => observer.disconnect()
  }, [])

  const amounts = days.map(day => Number(day.amount))
  const max = Math.max(0, ...amounts)
  const subscriptions = days.reduce((sum, day) => sum + Number(day.subscriptions), 0)
  const dates = days.map(day => toDate(day.date))
  const first = dates[0]
  const last = dates[dates.length - 1]
  const { width, height } = size
  const column = days.length ? width / days.length : 0
  const bar = column * 0.6
  const plot = Math.max(0, height - AXIS - 4)
  const hovered = hover !== undefined ? days[hover] : undefined
  const hoveredDate = hover !== undefined ? dates[hover] : undefined
  const center = hover !== undefined ? hover * column + column / 2 : 0

  return (
    <div className="flex h-full min-w-0 flex-col">
      <div className="flex items-baseline justify-between gap-3">
        <span className="text-[13px] font-medium">Scheduled invoicing</span>
        <span className="text-[13px] tabular-nums">{money(total)}</span>
      </div>
      <p className="mt-0.5 text-xs text-muted-foreground">
        {formatCount(subscriptions)} {plural(subscriptions, 'subscription', 'subscriptions')} ·
        committed fees only
      </p>
      {first && last && (
        <p className="sr-only">{`Scheduled invoicing ${money(total)}, ${dayRange(first, last)}`}</p>
      )}
      <div ref={ref} aria-hidden className="relative mt-4 min-h-[76px] flex-1">
        {width > 0 && (
          <svg
            width={width}
            height={height}
            className="block"
            onPointerMove={event => {
              const box = event.currentTarget.getBoundingClientRect()
              const i = Math.floor((event.clientX - box.left) / (column || 1))
              setHover(Math.max(0, Math.min(days.length - 1, i)))
            }}
            onPointerLeave={() => setHover(undefined)}
          >
            {hover !== undefined && (
              <rect
                x={hover * column}
                y={0}
                width={column}
                height={height - AXIS + 2}
                rx={3}
                className="fill-foreground/[0.06]"
              />
            )}
            {amounts.map((amount, i) => {
              const h = amount > 0 && max > 0 ? Math.max(2, (amount / max) * plot) : 1
              return (
                <rect
                  key={i}
                  x={i * column + (column - bar) / 2}
                  y={height - AXIS - h}
                  width={bar}
                  height={h}
                  rx={1}
                  className={amount > 0 ? cn('fill-current', CHART_COLOR) : 'fill-foreground/10'}
                />
              )
            })}
            {dates.map((date, i) =>
              date && date.getDate() === 1 ? (
                <text
                  key={i}
                  x={i * column + column / 2}
                  y={height - 2}
                  textAnchor="middle"
                  fontSize={11}
                  className="fill-muted-foreground"
                >
                  {format(date, 'MMM d')}
                </text>
              ) : null
            )}
          </svg>
        )}
        {hovered && hoveredDate && (
          <div
            className={cn(chartTooltipClass, 'absolute top-0 z-10')}
            style={{
              width: TIP,
              left: Math.max(0, center + 14 + TIP > width ? center - 14 - TIP : center + 14),
            }}
          >
            <div className={chartTooltipTitleClass}>{format(hoveredDate, 'MMM d, yyyy')}</div>
            {hovered.amount > 0n ? (
              <div className="flex items-center justify-between gap-3 leading-5">
                <span>
                  {formatCount(hovered.subscriptions)}{' '}
                  {plural(hovered.subscriptions, 'subscription', 'subscriptions')}
                </span>
                <span className="font-medium tabular-nums">{money(hovered.amount)}</span>
              </div>
            ) : (
              <div className="leading-5 text-muted-foreground">Nothing scheduled</div>
            )}
          </div>
        )}
      </div>
    </div>
  )
}
