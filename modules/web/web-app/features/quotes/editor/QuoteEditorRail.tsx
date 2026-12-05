import { Skeleton, Tabs, TabsList, TabsTrigger, cn } from '@md/ui'
import { useDeferredValue, useLayoutEffect, useRef, useState } from 'react'

import { CONTAINER, SEGMENT, SEGMENTED } from '@/features/pricing/lines/editorStyles'
import { QuoteView } from '@/features/quotes/QuoteView'
import { firstInvoiceShown, visibleRecurring } from '@/features/quotes/QuoteViewTotals'
import { withPricedLines } from '@/features/quotes/editor/quotePreview'
import { useEditorTotals, useQuoteTotals } from '@/features/quotes/editor/useQuoteTotals'
import { withServerCouponOffers } from '@/features/quotes/quoteTerms'
import { phaseInvoicedText } from '@/features/subscriptions/phaseInvoiced'
import { formatDateOnly } from '@/lib/utils/date'
import { SubscriptionFeeBillingPeriod } from '@/rpc/api/subscriptions/v1/models_pb'
import { formatMajor } from '@/utils/numbers'


import type { PhaseFigure } from '@/edition/types'
import type { QuoteFormValues } from '@/features/quotes/editor/quoteFormSchema'
import type { QuotePreview } from '@/features/quotes/editor/quotePreview'
import type { MinimumCommitment } from '@/rpc/api/plans/v1/models_pb'
import type { CreateQuote, QuoteTotals } from '@/rpc/api/quotes/v1/models_pb'
import type { ReactNode } from 'react'

export type RailTab = 'summary' | 'preview'

const PER: Partial<Record<SubscriptionFeeBillingPeriod, string>> = {
  [SubscriptionFeeBillingPeriod.MONTHLY]: 'month',
  [SubscriptionFeeBillingPeriod.QUARTERLY]: 'quarter',
  [SubscriptionFeeBillingPeriod.SEMIANNUAL]: 'half-year',
  [SubscriptionFeeBillingPeriod.YEARLY]: 'year',
}

const Kv = ({ label, value, note }: { label: string; value: ReactNode; note?: ReactNode }) => (
  <div className="flex justify-between gap-3 px-3.5 py-2.5 text-[13px] [&+&]:border-t-[0.5px] [&+&]:border-foreground/[0.08]">
    <span className="whitespace-nowrap text-muted-foreground">{label}</span>
    <span className="flex flex-col items-end text-right tabular-nums">
      {value}
      {note && <span className="text-xs text-muted-foreground">{note}</span>}
    </span>
  </div>
)

/**
 * The deal in figures, as a new subscription's summary: its first year, its first invoice, and
 * what each phase bills a month, at least its minimum.
 */
const QuoteSummary = ({
  totals,
  figures,
  firstMinimum = 0,
  pending,
}: {
  totals?: QuoteTotals
  figures?: PhaseFigure[]
  /** The quote's own minimum a period (major units). */
  firstMinimum?: number
  /** Why there are no figures yet. */
  pending?: string
}) => {
  if (pending && !totals)
    return (
      <p className={cn(CONTAINER, 'px-4 py-6 text-center text-[13px] text-muted-foreground')}>
        {pending}
      </p>
    )
  if (!totals)
    return (
      <div className="flex flex-col gap-2" aria-busy="true">
        <Skeleton height={34} width="60%" />
        <Skeleton height={120} />
      </div>
    )
  const currency = totals.currency
  const yearOne = totals.contract?.years[0] ?? totals.contract?.annual
  const first = firstInvoiceShown(totals)
  const minimums: number[] = []
  figures?.forEach((figure, i) => {
    const m = figure.minimum
    minimums.push(
      i === 0
        ? firstMinimum
        : m.mode === 'amount'
          ? Number(m.amount)
          : m.mode === 'ended'
            ? 0
            : (minimums[i - 1] ?? 0)
    )
  })
  return (
    <>
      {yearOne && (
        <div className="flex flex-col gap-0.5">
          <span className="text-[13px] text-muted-foreground">Contract value, year one</span>
          <span className="text-[28px] font-medium leading-[34px] tabular-nums">
            {formatMajor(yearOne, currency)}
          </span>
          <span className="text-xs text-faint-foreground">Before tax and usage</span>
        </div>
      )}
      <div className={CONTAINER}>
        <Kv
          label="First invoice"
          value={first !== undefined ? formatMajor(first, currency) : '—'}
          note={totals.firstInvoiceOn ? formatDateOnly(totals.firstInvoiceOn) : 'On signing'}
        />
        {figures && figures.length > 0
          ? figures.map((figure, i) => {
              const monthly = Number(figure.monthly ?? 0)
              const floor = Math.max(monthly, minimums[i] ?? 0)
              return (
                <Kv
                  key={i}
                  label={figures.length > 1 ? figure.label : 'Recurring'}
                  value={
                    phaseInvoicedText(figure, minimums[i], n => formatMajor(n, currency)) ??
                    `${formatMajor(floor, currency)} / month`
                  }
                  note={
                    [
                      figure.plan ? `on ${figure.plan}` : undefined,
                      floor > monthly + 0.004
                        ? `minimum · charges ${formatMajor(monthly, currency)}`
                        : undefined,
                      figure.usage ? '+ usage' : undefined,
                    ]
                      .filter(Boolean)
                      .join(' · ') || undefined
                  }
                />
              )
            })
          : visibleRecurring(totals).map(r => (
              <Kv
                key={r.period}
                label="Recurring"
                value={`${formatMajor(r.amount, currency)} / ${PER[r.period] ?? 'period'}`}
                note={totals.hasUsage ? '+ usage' : undefined}
              />
            ))}
      </div>
    </>
  )
}

/** The document's own width; the pane scales it down to fit, never up. */
const PAPER_WIDTH = 816
/** The sheet's largest size in the pane: a reading size, with room around it. */
const MAX_SCALE = 0.75
/** The sheet: a step lighter than the pane, a hairline edge, the preview's type (see
 *  `.mt-quote-paper` in main.css), and at least a page tall (A4's height for that width,
 *  816 × √2), so a short quote still reads as a sheet. */
/** Lifted off the canvas: a hairline shadow edge and a soft drop. */
const SHEET_SHADOW = 'shadow-[0_0_0.5px_rgba(0,0,0,0.12),0_24px_12px_rgba(0,0,0,0.08)]'

const PAPER_CLASS =
  'mt-quote-paper min-h-[1154px] rounded-none border-[0.5px] border-black/10 dark:border-foreground/12 dark:bg-[color-mix(in_srgb,hsl(var(--card-table))_86%,hsl(var(--foreground)))]'

const setInert = (element: HTMLDivElement | null) => element?.setAttribute('inert', '')

/** The whole document, with the totals of the same request as the side preview's (cached). */
export const QuoteFullPreview = ({
  preview,
  totalsRequest,
  quoteId,
  minimumCommitment,
}: {
  preview: QuotePreview
  totalsRequest?: CreateQuote
  quoteId?: string
  minimumCommitment?: MinimumCommitment
}) => {
  const { totals, priceSchedule, couponTerms, offer, pricedLines } = useQuoteTotals(
    totalsRequest,
    quoteId
  )
  const priced = withPricedLines(preview, pricedLines)
  return (
    <QuoteView
      quote={{
        ...priced.quote,
        priceSchedule,
        couponTerms: withServerCouponOffers(priced.quote.couponTerms, couponTerms),
      }}
      mode="preview"
      subscriptionComponents={priced.lines}
      minimumCommitment={minimumCommitment}
      totals={totals}
      offer={offer}
    />
  )
}

/**
 * Scales the document to fit the pane: its width and its height both, keeping the sheet's
 * proportions, never above its own size. The frame takes the scaled size, centred in the pane.
 */
const useFitToBox = () => {
  const bounds = useRef<HTMLDivElement>(null)
  const paper = useRef<HTMLDivElement>(null)
  const [fit, setFit] = useState({ scale: 0.5, width: 0, height: 0 })

  useLayoutEffect(() => {
    const measure = () => {
      if (!bounds.current || !paper.current) return
      // offsetHeight is the sheet's own height: the transform doesn't change it.
      const paperHeight = paper.current.offsetHeight
      const byWidth = bounds.current.clientWidth / PAPER_WIDTH
      // Fit to the pane's width; a sheet taller than the pane scrolls rather than shrinking.
      const scale = Math.min(MAX_SCALE, byWidth * 0.9)
      const width = PAPER_WIDTH * scale
      const height = paperHeight * scale
      setFit(prev =>
        prev.scale === scale && prev.width === width && prev.height === height
          ? prev
          : { scale, width, height }
      )
    }
    const observer = new ResizeObserver(measure)
    if (bounds.current) observer.observe(bounds.current)
    if (paper.current) observer.observe(paper.current)
    measure()
    return () => observer.disconnect()
  }, [])

  return { bounds, paper, ...fit }
}

interface QuoteEditorRailProps {
  buildPreview: (values: Partial<QuoteFormValues>) => QuotePreview
  /** The request of the totals; undefined when the pricing can't be expressed as one. */
  buildTotalsRequest: (values: Partial<QuoteFormValues>) => CreateQuote | undefined
  /** Why the totals can't be requested yet, in words for the user. */
  totalsBlockedReason?: string
  /** What the request needs is still loading. */
  totalsLoading: boolean
  minimumCommitment?: MinimumCommitment
  canOpenPreview: boolean
  onOpenPreview: () => void
  /** Totals need a customer: a template has none to price for. */
  withTotals?: boolean
  /** The draft edited, whose saved phases the totals price. */
  quoteId?: string
  /** Summary or Preview, its tabs at the top. */
  tab: RailTab
  onTabChange: (tab: RailTab) => void
  /** What each phase bills a month, from the phases. */
  figures?: PhaseFigure[]
  /** The quote's own minimum a period (major units). */
  firstMinimum?: number
}

/** The editor's side pane: the deal's summary, or the document as it stands, live. */
export const QuoteEditorRail = ({
  buildPreview,
  buildTotalsRequest,
  totalsBlockedReason,
  totalsLoading,
  minimumCommitment,
  canOpenPreview,
  onOpenPreview,
  withTotals = true,
  quoteId,
  tab,
  onTabChange,
  figures,
  firstMinimum,
}: QuoteEditorRailProps) => {
  const { values, ...totals } = useEditorTotals(
    buildTotalsRequest,
    !withTotals || Boolean(totalsBlockedReason) || totalsLoading,
    quoteId
  )
  const deferredValues = useDeferredValue(values)

  const preview = withPricedLines(buildPreview(deferredValues), totals.pricedLines)
  const { bounds, paper, scale, width, height } = useFitToBox()

  return (
    <>
      <Tabs value={tab} onValueChange={value => onTabChange(value as RailTab)}>
        <TabsList className={cn(SEGMENTED, 'w-full [&>button]:flex-1')}>
          <TabsTrigger value="summary" className={SEGMENT}>
            Summary
          </TabsTrigger>
          <TabsTrigger value="preview" className={SEGMENT}>
            Preview
          </TabsTrigger>
        </TabsList>
      </Tabs>
      {tab === 'summary' && withTotals && (
        <QuoteSummary
          totals={totals.totals}
          figures={figures}
          firstMinimum={firstMinimum}
          pending={totalsBlockedReason}
        />
      )}
      {/* The pane's whole box: the sheet scales to fit it and sits centred in it (my-auto, not
        items-center: a sheet past the box's height then scrolls from its top, not cut off there). */}
      <div
        ref={bounds}
        className={cn(
          'flex min-h-0 w-full flex-1 justify-center',
          tab !== 'preview' && withTotals && 'hidden'
        )}
      >
        <div
          className="relative shrink-0"
          style={{ width: width || undefined, height: height || undefined }}
        >
          <div
            ref={el => {
              paper.current = el
              setInert(el)
            }}
            aria-hidden
            className={cn(
              'pointer-events-none absolute left-0 top-0 origin-top-left',
              SHEET_SHADOW
            )}
            style={{ width: PAPER_WIDTH, transform: `scale(${scale})` }}
          >
            <QuoteView
              quote={{
                ...preview.quote,
                priceSchedule: totals.priceSchedule,
                couponTerms: withServerCouponOffers(preview.quote.couponTerms, totals.couponTerms),
              }}
              mode="preview"
              subscriptionComponents={preview.lines}
              minimumCommitment={minimumCommitment}
              totals={totals.totals}
              offer={totals.offer}
              className={PAPER_CLASS}
            />
          </div>
          {canOpenPreview && (
            <button
              type="button"
              onClick={onOpenPreview}
              className="absolute inset-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
              aria-label="Open the preview as the customer sees it"
            />
          )}
        </div>
      </div>
    </>
  )
}
