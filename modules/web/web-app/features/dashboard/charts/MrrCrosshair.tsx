import { ComputedSeries, LineSeries } from '@nivo/line'
import dayjs from 'dayjs'
import { useMemo, useRef } from 'react'

import { chartTooltipTitleClass } from '@/components/charts/chartTheme'
import { useCurrency } from '@/hooks/useCurrency'

import { Crosshair } from './Crosshair'
import { ChartInterval, getTooltipFormat, keepWithinRange } from './utils'

interface MrrCrosshairProps {
  interval: ChartInterval
  containerRef: React.RefObject<HTMLDivElement | null>
  serie: ComputedSeries<LineSeries>[]
  tooltip: TooltipProps
  // Left margin of the nivo chart. `position.x` is relative to the inner
  // drawing area, so we offset by it to align with the container.
  marginLeft?: number
}

interface TooltipProps {
  format: 'currency' | 'percent' | 'number'
  labels: Record<string, string>
  render?: (data: Record<string, unknown>) => React.ReactNode
}

export const MrrCrosshair: React.FC<MrrCrosshairProps> = ({
  serie,
  interval,
  containerRef,
  tooltip,
  marginLeft = 0,
}: MrrCrosshairProps) => {
  const { formatAmount } = useCurrency()

  const tooltipRef = useRef<HTMLDivElement>(null)
  const first = serie?.[0]

  const tooltipLeft = useMemo(() => {
    const windowWidth = window.innerWidth
    const containerBox = containerRef.current?.getBoundingClientRect()
    const tooltipRect = tooltipRef.current?.getBoundingClientRect()

    if (!tooltipRect) {
      return -999999
    }

    const offset = 8

    return keepWithinRange(first?.data[0].position.x + marginLeft + offset, {
      min: 0,
      max: windowWidth - (containerBox?.left ?? 0) - tooltipRect.width - offset,
    })
  }, [first, marginLeft, tooltipRef.current, containerRef.current])

  if (!serie || !serie[0]) {
    return null
  }

  return (
    <>
      <Crosshair.Line
        style={{
          left: `${serie[0].data[0].position.x + marginLeft}px`,
        }}
      />
      <Crosshair.Tooltip style={{ left: tooltipLeft }} ref={tooltipRef}>
        <h3 className={chartTooltipTitleClass}>
          {dayjs(first.data[0].data.x).format(getTooltipFormat(interval))}
        </h3>
        {serie.map(serie => {
          if (serie?.data[0].data.y === null) return null
          return (
            <div key={serie.id}>
              <div className="flex justify-between gap-4">
                <span className="text-muted-foreground">
                  {tooltip.labels[serie.id] ?? 'unknown serie'}
                </span>
                <span className="font-medium tabular-nums">
                  {/*  TODO we should not need /100 */}
                  {tooltip.format === 'currency' &&
                    formatAmount((serie?.data[0].data.y as number) / 100)}{' '}
                  {tooltip.format === 'percent' && (serie?.data[0].data.y as number)}
                  {tooltip.format === 'number' && (serie?.data[0].data.y as number)}
                </span>
              </div>
              {tooltip.render && tooltip.render(serie.data[0].data)}
            </div>
          )
        })}
      </Crosshair.Tooltip>
    </>
  )
}
