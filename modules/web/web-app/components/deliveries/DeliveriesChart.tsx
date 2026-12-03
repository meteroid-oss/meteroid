import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger, cn } from '@md/ui'

import {
  type DeliveryOutcomes,
  outcomesOf,
  outcomesTotal,
  successRate,
} from '@/components/deliveries/outcomes'
import { CONTAINER, SECTION_TITLE } from '@/features/pricing/lines/editorStyles'

/** One day's deliveries by outcome: a webhook endpoint's or a notification channel's. */
export interface DailyOutcomeCounts {
  day: string
  succeeded: bigint
  failed: bigint
  retrying: bigint
  cancelled: bigint
}

const DAYS = 7
const BAR_AREA_PX = 96
/** The chart's whole height (the rate, its line, the bars and their labels): an empty or loading
 * chart keeps it, so the page does not jump when the numbers arrive. */
const CHART_HEIGHT_PX = 180
/** Without a delivery: the frame keeps a chart's presence, for its one line. */
const EMPTY_HEIGHT_PX = 128

interface Day extends DeliveryOutcomes {
  key: string
  label: string
}

/** Stacked top to bottom; retrying and cancelled only appear in the legend when present. */
const SEGMENTS: { key: keyof DeliveryOutcomes; label: string; color: string }[] = [
  { key: 'cancelled', label: 'Cancelled', color: 'bg-muted-foreground/40' },
  { key: 'failed', label: 'Failed', color: 'bg-destructive' },
  { key: 'retrying', label: 'Retrying', color: 'bg-warning' },
  { key: 'succeeded', label: 'Succeeded', color: 'bg-success' },
]
const ALWAYS_IN_LEGEND: (keyof DeliveryOutcomes)[] = ['succeeded', 'failed']

/** The last 7 calendar days, oldest first, with zero for days without deliveries. */
const lastDays = (stats: DailyOutcomeCounts[]): Day[] => {
  const byDay = new Map(stats.map(s => [s.day, s]))
  return Array.from({ length: DAYS }, (_, index) => {
    const date = new Date()
    date.setUTCDate(date.getUTCDate() - (DAYS - 1 - index))
    const key = date.toISOString().slice(0, 10)
    const found = byDay.get(key)
    return {
      key,
      label: date.toLocaleDateString('en-US', { weekday: 'short', timeZone: 'UTC' }),
      ...(found ? outcomesOf(found) : { succeeded: 0, failed: 0, retrying: 0, cancelled: 0 }),
    }
  })
}

const summary = (totals: DeliveryOutcomes): string => {
  const total = outcomesTotal(totals)
  const parts = [`${total.toLocaleString()} deliveries`]
  if (totals.failed > 0) parts.push(`${totals.failed.toLocaleString()} failed`)
  if (totals.retrying > 0) parts.push(`${totals.retrying.toLocaleString()} retrying`)
  if (totals.cancelled > 0) parts.push(`${totals.cancelled.toLocaleString()} cancelled`)
  return `succeeded · ${parts.join(', ')}`
}

/**
 * "Deliveries · last 7 days": the section's title, then the chart in its one frame. A webhook
 * endpoint's overview and a notification channel's.
 */
export const DeliveriesSection = ({
  stats,
  isLoading = false,
}: {
  stats: DailyOutcomeCounts[]
  isLoading?: boolean
}) => (
  <section className="flex flex-col gap-3">
    <h3 className={SECTION_TITLE}>Deliveries · last 7 days</h3>
    <div className={cn(CONTAINER, 'p-4')}>
      <DeliveriesChart stats={stats} isLoading={isLoading} />
    </div>
  </section>
)

/**
 * Headline success rate over 7 days, with daily bars by outcome below it. Without a delivery in
 * those days, one line in the chart's place (no empty bars, no rate).
 */
export const DeliveriesChart = ({
  stats,
  isLoading = false,
}: {
  stats: DailyOutcomeCounts[]
  /** Still fetching: the chart's room, blank. */
  isLoading?: boolean
}) => {
  const days = lastDays(stats)
  const totals: DeliveryOutcomes = {
    succeeded: days.reduce((sum, d) => sum + d.succeeded, 0),
    failed: days.reduce((sum, d) => sum + d.failed, 0),
    retrying: days.reduce((sum, d) => sum + d.retrying, 0),
    cancelled: days.reduce((sum, d) => sum + d.cancelled, 0),
  }
  const max = Math.max(1, ...days.map(outcomesTotal))
  const rate = successRate(totals)
  const legend = [...SEGMENTS]
    .reverse()
    .filter(s => ALWAYS_IN_LEGEND.includes(s.key) || totals[s.key] > 0)

  if (isLoading || outcomesTotal(totals) === 0) {
    return (
      <div
        className="flex items-center justify-center text-[13px] text-muted-foreground"
        style={{ height: isLoading ? CHART_HEIGHT_PX : EMPTY_HEIGHT_PX }}
      >
        {isLoading ? null : 'No deliveries in the last 7 days.'}
      </div>
    )
  }

  return (
    <div className="space-y-4">
      <div className="flex items-end justify-between gap-4">
        <div>
          <div className="text-2xl font-semibold">{rate}</div>
          <div className="text-xs text-muted-foreground">{summary(totals)}</div>
        </div>
        <div className="flex items-center gap-3 text-xs text-muted-foreground">
          {legend.map(segment => (
            <span key={segment.key} className="flex items-center gap-1.5">
              <span className={`h-2 w-2 rounded-sm ${segment.color}`} /> {segment.label}
            </span>
          ))}
        </div>
      </div>

      <TooltipProvider>
        <div className="flex items-end gap-2" style={{ height: BAR_AREA_PX + 20 }}>
          {days.map(day => {
            const bars = SEGMENTS.map(segment => ({
              ...segment,
              px: Math.round((day[segment.key] / max) * BAR_AREA_PX),
            })).filter(bar => day[bar.key] > 0)
            return (
              <Tooltip key={day.key}>
                <TooltipTrigger asChild>
                  <div className="flex h-full flex-1 cursor-default flex-col items-center justify-end gap-1">
                    <div className="flex w-full max-w-[28px] flex-col justify-end gap-[2px]">
                      {bars.map((bar, index) => (
                        <div
                          key={bar.key}
                          className={`w-full ${bar.color} ${index === 0 ? 'rounded-t-[4px]' : ''}`}
                          style={{ height: Math.max(bar.px, 2) }}
                        />
                      ))}
                      {bars.length === 0 && <div className="h-px w-full bg-foreground/12" />}
                    </div>
                    <span className="text-[11px] text-muted-foreground">{day.label}</span>
                  </div>
                </TooltipTrigger>
                <TooltipContent>
                  <div className="text-xs">
                    <div className="font-medium">{day.key}</div>
                    {[...SEGMENTS].reverse().map(segment =>
                      ALWAYS_IN_LEGEND.includes(segment.key) || day[segment.key] > 0 ? (
                        <div key={segment.key}>
                          {day[segment.key].toLocaleString()} {segment.label.toLowerCase()}
                        </div>
                      ) : null
                    )}
                  </div>
                </TooltipContent>
              </Tooltip>
            )
          })}
        </div>
      </TooltipProvider>
    </div>
  )
}
