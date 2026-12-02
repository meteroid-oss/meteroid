import { ComputedDatum, ComputedSeries, LineCustomSvgLayerProps, LineSeries } from '@nivo/line'
import { useRef } from 'react'

const DEFAULT_PADDING = 8

interface ActiveSerieLayerProps extends LineCustomSvgLayerProps<LineSeries> {
  setSerie: React.Dispatch<React.SetStateAction<ComputedSeries<LineSeries>[]>>
}

/**
 * Layer that finds the closest serie to the pointer and sets it as the active serie
 */
export const ActiveSerieLayer: React.FC<ActiveSerieLayerProps> = ({
  innerHeight,
  innerWidth,
  series,
  setSerie,
}: ActiveSerieLayerProps) => {
  const rect = useRef<SVGRectElement>(null)

  const width = innerWidth + DEFAULT_PADDING * 2
  const getSerie = (
    event: React.PointerEvent<SVGRectElement> | React.MouseEvent
  ): ComputedSeries<LineSeries>[] => {
    const layerBounds = rect.current!.getBoundingClientRect()
    const xOffset = event.clientX - layerBounds.x - DEFAULT_PADDING

    return series
      .map(serie => {
        const nearestDatum = serie.data.reduce((prev, curr) => {
          const offsetCurr = curr.position.x - xOffset
          const offsetPrev = prev.position.x - xOffset
          return Math.abs(offsetCurr) < Math.abs(offsetPrev) ? curr : prev
        }, serie.data?.[0] as ComputedDatum<LineSeries>)

        return {
          ...serie,
          data: [nearestDatum],
        }
      })
      // Put the series whose nearest point sits closest to the pointer first, so a
      // consumer anchoring off serie[0] (crosshair line + label) follows the pointer
      // across series with different x-domains — e.g. an actuals + forecast pair, where
      // the actuals otherwise clamp to their last point over the forecast tail. Series
      // sharing one x-domain tie here, so the stable sort leaves their order untouched.
      .sort(
        (a, b) =>
          Math.abs(a.data[0].position.x - xOffset) - Math.abs(b.data[0].position.x - xOffset)
      )
  }

  return (
    <g transform={`translate(-${DEFAULT_PADDING},0)`}>
      <rect
        ref={rect}
        height={innerHeight}
        width={width}
        onPointerMove={ev => setSerie(getSerie(ev))}
        onPointerUp={ev => rect.current!.releasePointerCapture(ev.pointerId)}
        onPointerDown={ev => rect.current!.setPointerCapture(ev.pointerId)}
        onPointerLeave={() => setSerie([])}
        fillOpacity={0}
      />
    </g>
  )
}
