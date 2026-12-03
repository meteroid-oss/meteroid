import { cn } from '@md/ui'
import { useLayoutEffect, useMemo, useRef, useState } from 'react'

import { dayRange, shortDay, toDate } from '@/features/dashboard/home/format'

import type { Money } from '@/features/dashboard/home/format'
import type { HomeOutlookResponse_Day } from '@/rpc/api/stats/v1/home_pb'

const BAR_AREA = 64
const LANE = 16
const LABEL_GAP = 8
const LABELLED_DAYS = 3

interface Label {
  index: number
  text: string
}

interface Placed {
  left: number
  lane: number
}

/** Left-to-right, each label in the lowest lane where it clears the one before it. */
const placeLabels = (centers: number[], widths: number[], width: number): Placed[] => {
  const order = centers.map((_, i) => i).sort((a, b) => centers[a] - centers[b])
  const laneEnds: number[] = []
  const placed: Placed[] = new Array(centers.length)
  for (const i of order) {
    const left = Math.min(Math.max(centers[i] - widths[i] / 2, 0), Math.max(width - widths[i], 0))
    let lane = laneEnds.findIndex(end => end + LABEL_GAP <= left)
    if (lane === -1) {
      lane = laneEnds.length
      laneEnds.push(0)
    }
    laneEnds[lane] = left + widths[i]
    placed[i] = { left, lane }
  }
  return placed
}

const samePlacement = (a: Placed[], b: Placed[]) =>
  a.length === b.length && a.every((p, i) => p.left === b[i].left && p.lane === b[i].lane)

export const ScheduledInvoicing = ({
  days,
  total,
  money,
}: {
  days: HomeOutlookResponse_Day[]
  total: bigint
  money: Money
}) => {
  const amounts = days.map(day => Number(day.amount))
  const max = Math.max(0, ...amounts)

  const labels: Label[] = useMemo(
    () =>
      days
        .map((day, index) => ({ day, index }))
        .filter(({ day }) => day.amount > 0n)
        .sort((a, b) => Number(b.day.amount - a.day.amount))
        .slice(0, LABELLED_DAYS)
        .map(({ day, index }) => ({
          index,
          text: day.topCustomer
            ? `${day.topCustomer.name} · ${money(day.topCustomer.amount)}`
            : money(day.amount),
        })),
    [days, money]
  )
  const labelled = new Set(labels.map(label => label.index))

  const container = useRef<HTMLDivElement>(null)
  const labelRefs = useRef<(HTMLSpanElement | null)[]>([])
  const [width, setWidth] = useState(0)
  const [placed, setPlaced] = useState<Placed[]>([])

  useLayoutEffect(() => {
    const element = container.current
    if (!element) return
    const observer = new ResizeObserver(([entry]) => setWidth(entry.contentRect.width))
    observer.observe(element)
    return () => observer.disconnect()
  }, [])

  useLayoutEffect(() => {
    if (width === 0 || days.length === 0) return
    const centers = labels.map(label => ((label.index + 0.5) / days.length) * width)
    const widths = labels.map((_, i) => labelRefs.current[i]?.offsetWidth ?? 0)
    const next = placeLabels(centers, widths, width)
    setPlaced(previous => (samePlacement(previous, next) ? previous : next))
  }, [labels, width, days.length])

  const lanes = placed.length === labels.length ? Math.max(0, ...placed.map(p => p.lane + 1)) : 1
  const first = toDate(days[0]?.date)
  const middle = toDate(days[Math.floor((days.length - 1) / 2)]?.date)
  const last = toDate(days[days.length - 1]?.date)

  return (
    <div className="flex min-w-0 flex-col gap-2">
      <div className="flex items-baseline gap-3">
        <span className="flex flex-1 flex-wrap items-baseline gap-x-2">
          <span className="text-[13px] font-medium">Scheduled invoicing</span>
          <span className="text-xs text-faint-foreground">Committed fees only</span>
        </span>
        <span className="font-display text-[21px] leading-7 tabular-nums">{money(total)}</span>
      </div>
      {first && last && (
        <p className="sr-only">{`Scheduled invoicing ${money(total)}, ${dayRange(first, last)}`}</p>
      )}
      <div ref={container} aria-hidden className="relative">
        <div className="relative" style={{ height: lanes * LANE }}>
          {labels.map((label, i) => (
            <span
              key={label.index}
              ref={element => {
                labelRefs.current[i] = element
              }}
              className={cn(
                'absolute whitespace-nowrap text-[11px] leading-4 text-foreground/80 tabular-nums',
                !placed[i] && 'invisible'
              )}
              style={{ left: placed[i]?.left ?? 0, bottom: (placed[i]?.lane ?? 0) * LANE }}
            >
              {label.text}
            </span>
          ))}
        </div>
        <svg
          viewBox={`0 0 ${Math.max(days.length, 1) * 10} ${BAR_AREA}`}
          preserveAspectRatio="none"
          className="block w-full"
          style={{ height: BAR_AREA }}
        >
          {amounts.map((amount, i) => {
            const height = amount > 0 && max > 0 ? Math.max(2, (amount / max) * BAR_AREA) : 1
            return (
              <rect
                key={i}
                x={i * 10 + 1.5}
                y={BAR_AREA - height}
                width={7}
                height={height}
                className={
                  labelled.has(i)
                    ? 'fill-brand'
                    : amount > 0
                      ? 'fill-foreground/25'
                      : 'fill-foreground/10'
                }
              />
            )
          })}
        </svg>
      </div>
      {first && middle && last && (
        <div
          aria-hidden
          className="flex justify-between text-[11px] text-muted-foreground tabular-nums"
        >
          <span>{shortDay(first)}</span>
          <span>{shortDay(middle)}</span>
          <span>{shortDay(last)}</span>
        </div>
      )}
    </div>
  )
}
