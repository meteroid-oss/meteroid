import { Popover, PopoverContent, PopoverTrigger } from '@md/ui'
import { useEffect, useRef, useState } from 'react'
import { Link } from 'react-router'

import { unratedKeyLabel, unratedUsageTitle } from '@/features/credit/unratedUsage'
import { useBasePath } from '@/hooks/useBasePath'

import type { UnratedMetricUsage } from '@/rpc/api/wallets/v1/models_pb'
import type { PointerEvent } from 'react'

/** How the details are open: a hover closes when the pointer leaves, a click stays until
 * dismissed. */
type Opened = 'closed' | 'hover' | 'click'

const CLOSE_DELAY_MS = 150

const link = 'underline decoration-foreground/40 underline-offset-[3px] hover:decoration-current'

/** A warning chip: the balance shown leaves out usage no rate prices yet. The details open on
 * hover or click. It takes the room its row leaves and, where that is narrower than its label,
 * shows only its dot, so the title beside it is never cut. */
export const UnratedUsageChip = ({ metrics }: { metrics: UnratedMetricUsage[] }) => {
  const [opened, setOpened] = useState<Opened>('closed')
  const closing = useRef<ReturnType<typeof setTimeout>>(undefined)
  useEffect(() => {
    return () => clearTimeout(closing.current)
  }, [])

  if (metrics.length === 0) return null

  const hoverIn = (event: PointerEvent) => {
    if (event.pointerType !== 'mouse') return
    clearTimeout(closing.current)
    setOpened(current => (current === 'closed' ? 'hover' : current))
  }
  const hoverOut = (event: PointerEvent) => {
    if (event.pointerType !== 'mouse') return
    clearTimeout(closing.current)
    closing.current = setTimeout(
      () => setOpened(current => (current === 'hover' ? 'closed' : current)),
      CLOSE_DELAY_MS
    )
  }

  return (
    <div className="@container flex min-w-0 flex-1 justify-end">
      <Popover
        open={opened !== 'closed'}
        onOpenChange={open => {
          if (!open) setOpened('closed')
        }}
      >
        <PopoverTrigger
          onPointerEnter={hoverIn}
          onPointerLeave={hoverOut}
          onClick={event => {
            // Radix would toggle; a click on details a hover opened keeps them open instead.
            event.preventDefault()
            setOpened(current => (current === 'click' ? 'closed' : 'click'))
          }}
          aria-label={`${unratedUsageTitle(metrics)}, show details`}
          className="flex min-h-6 min-w-6 shrink-0 items-center justify-center gap-1.5 rounded-full bg-tag-warning-bg px-2 py-0.5 text-xs leading-4 text-tag-warning transition-colors hover:bg-tag-warning/20 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-current focus-visible:ring-offset-2 focus-visible:ring-offset-background"
        >
          <span aria-hidden className="size-1.5 shrink-0 rounded-full bg-current" />
          <span className="hidden whitespace-nowrap @[7.5rem]:inline">Unpriced usage</span>
        </PopoverTrigger>
        <PopoverContent
          align="end"
          onPointerEnter={hoverIn}
          onPointerLeave={hoverOut}
          onOpenAutoFocus={event => {
            if (opened === 'hover') event.preventDefault()
          }}
          className="flex w-80 flex-col p-0"
        >
          <UnratedUsageDetails metrics={metrics} />
        </PopoverContent>
      </Popover>
    </div>
  )
}

const UnratedUsageDetails = ({ metrics }: { metrics: UnratedMetricUsage[] }) => {
  const basePath = useBasePath()
  return (
    <>
      <div className="flex flex-col gap-1 border-b border-border px-4 pb-3 pt-4">
        <p className="text-[13px] font-semibold leading-[18px]">{unratedUsageTitle(metrics)}</p>
        <p className="text-xs leading-4 text-muted-foreground">
          This usage isn’t in the balance yet. Once a rate covers its dates, its cost is deducted.
        </p>
      </div>
      <ul className="max-h-72 overflow-y-auto overscroll-contain px-4 pb-3 pt-1">
        {metrics.map(metric => {
          const metricPath = `${basePath}/metrics/${metric.id}`
          return (
            <li
              key={metric.id}
              className="flex flex-col gap-1.5 border-t border-border py-2.5 first:border-t-0"
            >
              <div className="flex min-w-0 items-baseline justify-between gap-3">
                <Link
                  to={metricPath}
                  title={metric.name}
                  className={`min-w-0 truncate text-[13px] font-medium ${link}`}
                >
                  {metric.name}
                </Link>
                {metric.rateCard ? (
                  <Link
                    to={`${metricPath}?rateCard=${metric.rateCard.id}`}
                    className={`shrink-0 whitespace-nowrap text-xs ${link}`}
                  >
                    {metric.rateCard.name} rate card
                  </Link>
                ) : (
                  <span className="shrink-0 whitespace-nowrap text-xs text-muted-foreground">
                    Rates on the price
                  </span>
                )}
              </div>
              <div className="flex flex-wrap gap-1">
                {metric.keys.map(key => {
                  const label = unratedKeyLabel(key)
                  return (
                    <span
                      key={label}
                      title={label}
                      className="max-w-full truncate rounded bg-muted px-1.5 py-0.5 text-xs leading-4"
                    >
                      {label}
                    </span>
                  )
                })}
                {metric.moreKeys > 0 && (
                  <span className="px-1.5 py-0.5 text-xs leading-4 text-muted-foreground">
                    and {metric.moreKeys} more
                  </span>
                )}
              </div>
            </li>
          )
        })}
      </ul>
    </>
  )
}
