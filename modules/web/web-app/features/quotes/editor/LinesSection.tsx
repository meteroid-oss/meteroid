import { Skeleton, cn } from '@md/ui'
import { Gift, Ticket } from 'lucide-react'
import { useState } from 'react'

import { DiscountRow } from '@/features/pricing/lines/Island'
import { LinesEditor } from '@/features/pricing/lines/LinesEditor'
import { CONTAINER } from '@/features/pricing/lines/editorStyles'
import { couponGivesLabel } from '@/features/productCatalog/coupons/discountLabel'
import { EditorSection } from '@/features/quotes/editor/EditorSection'
import { useQuoteStart } from '@/features/quotes/editor/StartOfferCard'
import { discountedLines } from '@/features/quotes/editor/quotePreview'
import { useEditorTotals } from '@/features/quotes/editor/useQuoteTotals'

import type { StartTargets } from '@/edition/types'
import type { AddOnSelection } from '@/features/pricing/lines/addOnPrice'
import type { QuoteFormValues } from '@/features/quotes/editor/quoteFormSchema'
import type { EditorLine, QuoteV2State } from '@/features/quotes/editor/quoteV2'
import type { PriceComponentsState } from '@/features/subscriptions/pricecomponents/PriceComponentsLogic'
import type { GateState } from '@/hooks/useEntitlement'
import type { AddOn } from '@/rpc/api/addons/v1/models_pb'
import type { Coupon } from '@/rpc/api/coupons/v1/models_pb'
import type { TrialTerms } from '@/rpc/api/plans/v1/models_pb'
import type { PriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'
import type { CreateQuote } from '@/rpc/api/quotes/v1/models_pb'
import type { Dispatch, ReactNode, SetStateAction } from 'react'

type CouponSelection = { couponId: string }

interface LinesSectionProps {
  customerId?: string
  planVersionId?: string
  currency?: string
  /** The plan's charges as bought in `planOption`. */
  planComponents?: PriceComponent[]
  pricing: PriceComponentsState
  setPricing: Dispatch<SetStateAction<PriceComponentsState>>
  pricingErrors: string[]
  lines: EditorLine[]
  addOns: AddOnSelection[]
  setAddOns: Dispatch<SetStateAction<AddOnSelection[]>>
  availableAddOns: AddOn[]
  coupons: CouponSelection[]
  setCoupons: Dispatch<SetStateAction<CouponSelection[]>>
  availableCoupons: Coupon[]
  /** The plan's id: coupons made for other plans are left out. */
  planId?: string
  planName?: string
  /** The plan's trial, copied with its offer. */
  planTrial?: TrialTerms
  /** When the subscription starts and ends, above the lines when no price schedule takes it. */
  timeline?: ReactNode
  /** Features granted on top of the plan: their rows, their add put in the place given. */
  features?: (addTarget: HTMLElement | null) => ReactNode
  /** Under the lines, inside the pricing: the prices that change later; given the frame's places. */
  priceSchedule?: (startTargets?: StartTargets) => ReactNode
  exampleAmountByKey: Map<string, string | undefined>
  v2: QuoteV2State
  setV2: Dispatch<SetStateAction<QuoteV2State>>
  lineEditing: GateState
  /** The quote's minimum commitment, when the edition offers it. */
  /** The minimum's field, its "+ Minimum" put in the element given (beside "+ Discount"). */
  minimumCommitment?: (addTarget: HTMLElement | null) => ReactNode
  /** A quote prices for a customer; a template does not. */
  requireCustomer?: boolean
  /** The totals request: the estimate under the lines, and the discounted lines' amounts. */
  buildTotalsRequest?: (values: Partial<QuoteFormValues>) => CreateQuote | undefined
  /** Why the totals can't be requested yet, in words for the user. */
  totalsBlockedReason?: string
  totalsLoading?: boolean
  quoteId?: string
}

const noRequest = () => undefined

/**
 * The quoted subscription, as a new subscription's details: its free trial, then its first phase
 * in the shared editor (the plan's charges, fees, add-ons, each line's discount; the start offer
 * and coupons as its discounts; its minimum and features), the phases after it.
 */
export const LinesSection = ({
  customerId,
  planVersionId,
  currency,
  planComponents,
  pricing,
  setPricing,
  pricingErrors,
  lines,
  addOns,
  setAddOns,
  availableAddOns,
  coupons,
  setCoupons,
  availableCoupons,
  planId,
  planName,
  planTrial,
  timeline,
  features,
  priceSchedule,
  exampleAmountByKey,
  v2,
  setV2,
  lineEditing,
  minimumCommitment,
  requireCustomer = true,
  buildTotalsRequest,
  totalsBlockedReason,
  totalsLoading = false,
  quoteId,
}: LinesSectionProps) => {
  const [startTargets, setStartTargets] = useState<StartTargets>()
  const start = useQuoteStart({ planId, planName, planTrial })
  const totals = useEditorTotals(
    buildTotalsRequest ?? noRequest,
    !buildTotalsRequest || Boolean(totalsBlockedReason) || totalsLoading,
    quoteId
  )

  const ready = Boolean(
    planVersionId && (!requireCustomer || customerId) && currency && planComponents
  )

  const content = () => {
    if (!planVersionId) {
      return (
        <p className={cn(CONTAINER, 'px-4 py-6 text-center text-muted-foreground')}>
          Choose a plan under Quote details: its charges appear here.
        </p>
      )
    }
    if (requireCustomer && !customerId) {
      return (
        <p className={cn(CONTAINER, 'px-4 py-6 text-center text-muted-foreground')}>
          Choose the customer: the quote is priced for them.
        </p>
      )
    }
    if (!currency || !planComponents) {
      return (
        <div className="flex flex-col gap-2">
          <Skeleton height={36} />
          <Skeleton height={36} />
          <Skeleton height={36} />
        </div>
      )
    }

    const appliedCoupons = coupons.flatMap(c => {
      const coupon = availableCoupons.find(x => x.id === c.couponId)
      return coupon ? [coupon] : []
    })
    const discountRows = (
      <>
        {start.offer && (
          <DiscountRow
            icon={<Gift />}
            title={start.offer.name}
            meta={start.offer.meta}
            onRemove={start.offer.remove}
          />
        )}
        {appliedCoupons.map(coupon => (
          <DiscountRow
            key={coupon.id}
            icon={<Ticket />}
            title={coupon.code}
            meta={`Coupon · ${coupon.description || couponGivesLabel(coupon)}`}
            onRemove={() => setCoupons(prev => prev.filter(c => c.couponId !== coupon.id))}
          />
        ))}
      </>
    )
    const couponChoices = availableCoupons
      .filter(
        c =>
          !coupons.some(s => s.couponId === c.id) &&
          // A coupon made for other plans can't be redeemed on this one.
          (!planId || c.planIds.length === 0 || c.planIds.includes(planId))
      )
      .map(c => ({
        id: c.id,
        code: c.code,
        detail: c.description || couponGivesLabel(c),
        onPick: () => setCoupons(prev => [...prev, { couponId: c.id }]),
      }))

    return (
      <div className="flex flex-col">
        {/* Without a price schedule to hold it, the timeline sits above the lines. */}
        {!priceSchedule && timeline && <div className="pb-3">{timeline}</div>}
        <LinesEditor
          subject="quote"
          planVersionId={planVersionId}
          currency={currency}
          planComponents={planComponents}
          pricing={pricing}
          setPricing={setPricing}
          pricingErrors={pricingErrors}
          lines={lines}
          addOns={addOns}
          setAddOns={setAddOns}
          availableAddOns={availableAddOns}
          exampleAmountByKey={exampleAmountByKey}
          details={{
            v2,
            setV2,
            lineEditing: lineEditing === 'open',
            discounted: discountedLines(totals.pricedLines),
          }}
          minimumCommitment={minimumCommitment}
          discounts={{
            rows: discountRows,
            choices: { offers: start.offerChoices, coupons: couponChoices },
          }}
          features={features}
          trial={start.trialCard}
          onTargets={setStartTargets}
        />
        {priceSchedule?.(startTargets)}
      </div>
    )
  }

  return (
    <EditorSection
      id="quote-lines"
      title="Subscription details"
      aside={ready ? start.addTrialButton : undefined}
    >
      {content()}
    </EditorSection>
  )
}
