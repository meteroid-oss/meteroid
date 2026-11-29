import { useTooltip } from '@nivo/tooltip'
import { createElement } from 'react'

import type { BarDatum, BarItemProps } from '@nivo/bar'
import type { PartialTheme } from '@nivo/theming'

/**
 * One look for every chart in the app: quiet axes and grid, thin marks, text in the text inks.
 * The data is the only loud thing on a chart; everything else recedes.
 *
 * - Text: 11px, muted ink; tick values in tabular figures so they align.
 * - Grid: horizontal hairlines only, solid, a step off the surface; no axis rules or tick marks.
 * - Lines 2px; areas a ~10% wash; bars at most 24px wide, rounded 4px at the data end only.
 */

/** Tick and legend text. */
export const CHART_TEXT_SIZE = 11
/** Text ink for axes, legends and labels: never a series colour. */
export const CHART_TEXT = 'hsl(var(--muted-foreground))'
/** Gridlines: a hairline one step off the surface. */
export const CHART_GRID = 'hsl(var(--foreground) / 0.07)'

export const LINE_WIDTH = 2
/** The area under a single line: a wash of its colour, never a block. */
export const AREA_OPACITY = 0.1
/** Stacked bands carry the breakdown, so they need more body than a single wash. */
export const STACKED_AREA_OPACITY = 0.35
/** Horizontal gridlines and value ticks on the y axis: four is enough to read a level. */
export const Y_TICKS = 4
/** Time labels along the x axis before they crowd. */
export const X_TICKS = 5

export const MAX_BAR_WIDTH = 24
export const BAR_RADIUS = 4
/** The surface gap between stacked segments. */
export const STACK_GAP = 2

export const chartTheme: PartialTheme = {
  text: { fontSize: CHART_TEXT_SIZE, fill: CHART_TEXT, fontFamily: 'inherit' },
  axis: {
    domain: { line: { stroke: 'transparent', strokeWidth: 0 } },
    ticks: {
      line: { stroke: 'transparent', strokeWidth: 0 },
      text: {
        fontSize: CHART_TEXT_SIZE,
        fill: CHART_TEXT,
        fontFamily: 'inherit',
        fontVariantNumeric: 'tabular-nums',
      },
    },
    legend: { text: { fontSize: CHART_TEXT_SIZE, fill: CHART_TEXT } },
  },
  grid: { line: { stroke: CHART_GRID, strokeWidth: 1 } },
  crosshair: {
    line: { stroke: 'hsl(var(--foreground))', strokeWidth: 1, strokeOpacity: 0.2 },
  },
  legends: { text: { fontSize: CHART_TEXT_SIZE, fill: CHART_TEXT } },
  // Nivo's own tooltip box is white; ours is drawn by `chartTooltipClass`.
  tooltip: { container: { background: 'transparent', boxShadow: 'none', padding: 0 } },
}

/** Room around the plot for the axes: the left one fits a compact value (`$12.5K`). */
export const chartMargin = (
  overrides: Partial<{ top: number; right: number; bottom: number; left: number }> = {}
) => ({ top: 8, right: 12, bottom: 24, left: 48, ...overrides })

/** The time axis: no tick marks, the labels 8px under the plot. */
export const axisBottom = { tickSize: 0, tickPadding: 8, tickRotation: 0 }
/** The value axis: no tick marks, the labels 8px left of the plot, on the gridlines. */
export const axisLeft = { tickSize: 0, tickPadding: 8, tickValues: Y_TICKS }

/** A chart tooltip: the cards' surface, raised. */
export const chartTooltipClass =
  'pointer-events-none rounded-md border-[0.5px] border-foreground/12 bg-popover px-3 py-2 text-xs text-popover-foreground shadow-[0_4px_16px_rgba(0,0,0,0.16)]'
/** Its heading: the period or the category hovered. */
export const chartTooltipTitleClass = 'mb-1.5 text-[11px] text-muted-foreground'

/** The rounded data end of a bar: `up` rounds the top, else the bottom (a negative value). */
const barPath = (w: number, h: number, r: number, up: boolean) => {
  const rr = Math.max(0, Math.min(r, w / 2, h))
  return up
    ? `M0,${h}V${rr}Q0,0 ${rr},0H${w - rr}Q${w},0 ${w},${rr}V${h}Z`
    : `M0,0V${h - rr}Q0,${h} ${rr},${h}H${w - rr}Q${w},${h} ${w},${h - rr}V0Z`
}

/**
 * A Nivo bar drawn to the chart specs: at most 24px wide and centred in its band, rounded at
 * the data end and square on the baseline. In a stack every segment is square and a 2px surface
 * gap separates it from the next. Keeps Nivo's tooltip and handlers.
 */
export const cappedBar = (stacked = false) => {
  const CappedBar = <D extends BarDatum>({
    bar,
    isInteractive,
    tooltip,
    onClick,
    onMouseEnter,
    onMouseLeave,
  }: BarItemProps<D>) => {
    const { showTooltipFromEvent, hideTooltip } = useTooltip()
    const { data, ...rest } = bar
    const content = () => createElement(tooltip, { ...rest, ...data })

    const width = Math.min(bar.width, MAX_BAR_WIDTH)
    const x = bar.x + (bar.width - width) / 2
    const gap = stacked && bar.height > STACK_GAP * 2 ? STACK_GAP : 0
    const height = Math.max(0, bar.height - gap)
    const up = Number(data.value) >= 0
    const fill = (data as { fill?: string }).fill ?? bar.color

    const handlers = isInteractive
      ? {
          onMouseEnter: (e: React.MouseEvent<SVGRectElement>) => {
            onMouseEnter?.(data, e)
            showTooltipFromEvent(content(), e)
          },
          onMouseMove: (e: React.MouseEvent<SVGRectElement>) => showTooltipFromEvent(content(), e),
          onMouseLeave: (e: React.MouseEvent<SVGRectElement>) => {
            onMouseLeave?.(data, e)
            hideTooltip()
          },
          onClick: (e: React.MouseEvent<SVGRectElement>) => onClick?.({ color: bar.color, ...data }, e),
        }
      : {}

    return (
      <g transform={`translate(${x},${bar.y + (up ? gap : 0)})`}>
        {stacked ? (
          <rect width={width} height={height} fill={fill} />
        ) : (
          <path d={barPath(width, height, BAR_RADIUS, up)} fill={fill} />
        )}
        {/* The hit area is the whole band, not just the capped bar. */}
        <rect
          x={bar.x - x}
          width={bar.width}
          height={height}
          fill="transparent"
          {...handlers}
        />
      </g>
    )
  }
  return CappedBar
}
