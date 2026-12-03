import { Slot } from '@/edition'
import { dayRange, toDate } from '@/features/dashboard/home/format'
import { HOME_RANGES, useHomeFigures } from '@/features/dashboard/home/range'
import { Switcher } from '@/features/plans/ladder/Switcher'

import type { HomeRangeKey } from '@/features/dashboard/home/range'

const ITEMS = HOME_RANGES.map(value => ({ value, label: value }))

export const RangeBar = ({
  range,
  onRangeChange,
  showRange,
  showAside,
}: {
  range: HomeRangeKey
  onRangeChange: (range: HomeRangeKey) => void
  showRange: boolean
  showAside: boolean
}) => (
  <div className="flex min-h-7 flex-wrap items-center gap-x-3 gap-y-2">
    {showRange && (
      <>
        <Switcher
          value={range}
          items={ITEMS}
          onChange={onRangeChange}
          label="Range of the figures and the chart"
          size="sm"
        />
        <RangeDays range={range} />
      </>
    )}
    {showAside && (
      <div className="ml-auto flex items-center gap-3">
        <Slot name="home.rangeAside" />
      </div>
    )}
  </div>
)

const RangeDays = ({ range }: { range: HomeRangeKey }) => {
  const { data } = useHomeFigures(range)
  const from = toDate(data?.from)
  const to = toDate(data?.to)
  const previousFrom = toDate(data?.previousFrom)
  const previousTo = toDate(data?.previousTo)
  if (!from || !to) return null

  return (
    <span className="text-xs text-muted-foreground tabular-nums">
      {dayRange(from, to)}
      {previousFrom && previousTo && ` · vs ${dayRange(previousFrom, previousTo)}`}
    </span>
  )
}
