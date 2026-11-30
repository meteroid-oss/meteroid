import { useMutation } from '@connectrpc/connect-query'
import { Badge, Button } from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { ArrowUpDownIcon, Clock } from 'lucide-react'
import { type ReactNode } from 'react'
import { toast } from 'sonner'

import { useCreditUnits } from '@/features/pricing/CreditUnitPriceFields'
import { creditChargeName } from '@/features/pricing/creditCharge'
import { SubscriptionMinimumCommitment } from '@/features/subscriptions/SubscriptionMinimumCommitment'
import { SubscriptionSectionCard } from '@/features/subscriptions/SubscriptionSectionCard'
import {
  billingTiming,
  chargeSourceLabels,
  phaseHeading,
} from '@/features/subscriptions/chargeSource'
import { invalidateSubscriptionGrants } from '@/features/subscriptions/invalidateSubscriptionBilling'
import {
  billedSlots,
  feeBillingPeriod,
  formatSubscriptionFee,
  slotFeeTotal,
  slotFeeWords,
} from '@/features/subscriptions/utils/fees'
import { useQuery } from '@/lib/connectrpc'
import { rpcErrorMessage } from '@/lib/rpcError'
import { formatCurrencyNoRounding } from '@/lib/utils/numbers'
import { endCouponRedemption } from '@/rpc/api/offers/v1/offers-OffersService_connectquery'
import { SubscriptionFeeBillingPeriod } from '@/rpc/api/subscriptions/v1/models_pb'
import { getSlotsValue } from '@/rpc/api/subscriptions/v1/subscriptions-SubscriptionsService_connectquery'
import { useConfirmationModal } from 'providers/ConfirmationProvider'

import type { CurrentPhase } from '@/edition/types'
import type { AppliedCouponDetailed } from '@/rpc/api/coupons/v1/models_pb'
import type {
  SubscriptionComponent,
  SubscriptionDetails,
  SubscriptionFee,
  SubscriptionFee_SlotSubscriptionFee,
} from '@/rpc/api/subscriptions/v1/models_pb'

/** A seat charge to change: a plan charge, or an add-on of the subscription. */
export interface SlotUpdateData {
  priceComponentId?: string
  addOnId?: string
  unit: string
  currentSlots: number
  unitRate: string
  minSlots?: number
  maxSlots?: number
}

/** A seat ledger: the managed quantity counted (a fee recorded before quantities: its unit). */
export interface SeatLedger {
  unit: string
  quantityId?: string
}

const periodLabel: Record<SubscriptionFeeBillingPeriod, string> = {
  [SubscriptionFeeBillingPeriod.ONE_TIME]: 'Once',
  [SubscriptionFeeBillingPeriod.MONTHLY]: 'Monthly',
  [SubscriptionFeeBillingPeriod.QUARTERLY]: 'Quarterly',
  [SubscriptionFeeBillingPeriod.SEMIANNUAL]: 'Semiannual',
  [SubscriptionFeeBillingPeriod.YEARLY]: 'Yearly',
}

const feeTypeLabel = (fee: SubscriptionFee | undefined) => {
  switch (fee?.fee.case) {
    case 'rate':
      return 'Fixed fee'
    case 'oneTime':
      return 'One-time fee'
    case 'recurring':
      return 'Recurring fee'
    case 'capacity':
      return 'Capacity'
    case 'slot':
      return 'Seats'
    case 'usage':
      return 'Usage'
    case 'credit':
      return creditChargeName(fee.fee.value.rate, fee.fee.value.once)
    default:
      return ''
  }
}

export const SubscriptionFeeDetail = ({
  fee,
  currency,
  currentSlots,
  isLoadingSlots,
}: {
  fee: SubscriptionFee | undefined
  currency: string
  currentSlots?: number
  isLoadingSlots?: boolean
}) => {
  const creditUnits = useCreditUnits()
  if (!fee || !fee.fee.case) {
    return <span className="text-sm text-muted-foreground">-</span>
  }
  if (fee.fee.case === 'slot' && currentSlots !== undefined && !isLoadingSlots) {
    const slot = fee.fee.value
    const seats = billedSlots(slot, currentSlots)
    // A model prices the count (seats included, tiers, packs): read in words, never one rate.
    const priced = slot.model?.model.case
      ? `${seats} ${slot.unit}(s) · ${slotFeeWords(slot, currency)}`
      : `${formatCurrencyNoRounding(Number(slot.unitRate || 0), currency)} × ${seats} ${slot.unit}(s)`
    return (
      <div className="space-y-0.5">
        <div className="text-foreground tabular-nums">
          {formatCurrencyNoRounding(slotFeeTotal(slot, currentSlots).toString(), currency)}
        </div>
        <div className="text-xs text-muted-foreground">{priced}</div>
      </div>
    )
  }
  const formatted = formatSubscriptionFee(fee, currency, creditUnits)
  return (
    <div className="space-y-0.5">
      <div className="text-foreground">{formatted.amount}</div>
      {formatted.details && (
        <div className="text-xs text-muted-foreground">{formatted.details}</div>
      )}
      {formatted.breakdown && (
        <div className="whitespace-pre-line text-xs text-muted-foreground">
          {formatted.breakdown}
        </div>
      )}
    </div>
  )
}

const TermsRow = ({
  name,
  kind,
  value,
  action,
  source,
}: {
  name: ReactNode
  kind?: ReactNode
  value: ReactNode
  action?: ReactNode
  /** Where its price comes from: a phase, an amendment. */
  source?: string
}) => (
  <div className="grid grid-cols-1 gap-1 py-2.5 text-sm md:grid-cols-[11rem_9rem_minmax(0,1fr)_auto] md:items-start md:gap-4">
    <div className="flex flex-col items-start gap-1">
      <span className="font-medium text-foreground">{name}</span>
      {source && (
        <Badge variant="outline" size="sm" className="font-normal text-muted-foreground">
          {source}
        </Badge>
      )}
    </div>
    <span className="text-muted-foreground">{kind}</span>
    <div className="min-w-0">{value}</div>
    <div className="flex justify-end">{action}</div>
  </div>
)

/** "Monthly · Fixed fee" over "in advance". */
const KindCell = ({ label, fee }: { label: string; fee: SubscriptionFee | undefined }) => {
  const timing = billingTiming(fee)
  return (
    <span className="flex flex-col">
      <span>{label}</span>
      {timing && <span className="text-xs">{timing}</span>}
    </span>
  )
}

/** A seat charge's count, read by its quantity: charges counting one quantity share it. */
const useSeats = (subscriptionId: string, slot: SubscriptionFee_SlotSubscriptionFee | null) =>
  useQuery(
    getSlotsValue,
    { subscriptionId, unit: slot?.unit ?? '', quantityId: slot?.quantityId || undefined },
    { enabled: !!slot && Boolean(subscriptionId), refetchOnWindowFocus: false }
  )

/** Its ledger, then "change the seats" for those who manage subscriptions. */
const SeatActions = ({
  slot,
  target,
  current,
  loading,
  canManage,
  onUpdateSlot,
  onViewTransactions,
}: {
  slot: SubscriptionFee_SlotSubscriptionFee
  target: { priceComponentId?: string; addOnId?: string }
  current?: number
  loading: boolean
  canManage: boolean
  onUpdateSlot: (data: SlotUpdateData) => void
  onViewTransactions: (ledger: SeatLedger) => void
}) => (
  <div className="flex items-center gap-1">
    <Button
      variant="ghost"
      size="sm"
      onClick={() => onViewTransactions({ unit: slot.unit, quantityId: slot.quantityId })}
      disabled={loading}
      className="h-7 w-7 p-0"
      title="View slot transactions"
    >
      <Clock className="h-4 w-4" />
    </Button>
    {canManage && (
      <Button
        variant="ghost"
        size="sm"
        onClick={() =>
          onUpdateSlot({
            ...target,
            unit: slot.unit,
            currentSlots: current ?? slot.initialSlots,
            unitRate: slot.unitRate,
            minSlots: slot.minSlots,
            maxSlots: slot.maxSlots,
          })
        }
        disabled={loading}
        className="h-7 px-2 text-brand"
        title="Upgrade or downgrade"
      >
        <ArrowUpDownIcon className="h-4 w-4" />
      </Button>
    )}
  </div>
)

const PriceComponentRow = ({
  component,
  source,
  subscriptionId,
  currency,
  canManage,
  onUpdateSlot,
  onViewTransactions,
}: {
  component: SubscriptionComponent
  source?: string
  subscriptionId: string
  currency: string
  canManage: boolean
  onUpdateSlot: (data: SlotUpdateData) => void
  onViewTransactions: (ledger: SeatLedger) => void
}) => {
  const slot = component.fee?.fee.case === 'slot' ? component.fee.fee.value : null
  const slotsValueQuery = useSeats(subscriptionId, slot)

  const actions = slot && component.priceComponentId && (
    <SeatActions
      slot={slot}
      target={{ priceComponentId: component.priceComponentId }}
      current={slotsValueQuery.data?.currentValue}
      loading={slotsValueQuery.isLoading}
      canManage={canManage}
      onUpdateSlot={onUpdateSlot}
      onViewTransactions={onViewTransactions}
    />
  )

  return (
    <TermsRow
      name={component.name}
      source={source}
      kind={
        <KindCell
          label={`${periodLabel[feeBillingPeriod(component.period, component.fee)]} · ${feeTypeLabel(component.fee)}`}
          fee={component.fee}
        />
      }
      value={
        <SubscriptionFeeDetail
          fee={component.fee}
          currency={currency}
          currentSlots={slot ? slotsValueQuery.data?.currentValue : undefined}
          isLoadingSlots={!!slot && slotsValueQuery.isLoading}
        />
      }
      action={actions || undefined}
    />
  )
}

/** An add-on: one charging per seat bills its quantity's count, changed as a plan's seats. */
const AddOnRow = ({
  addOn,
  source,
  subscriptionId,
  currency,
  canManage,
  onUpdateSlot,
  onViewTransactions,
}: {
  addOn: SubscriptionDetails['addOns'][number]
  source?: string
  subscriptionId: string
  currency: string
  canManage: boolean
  onUpdateSlot: (data: SlotUpdateData) => void
  onViewTransactions: (ledger: SeatLedger) => void
}) => {
  const slot = addOn.fee?.fee.case === 'slot' ? addOn.fee.fee.value : null
  const slotsValueQuery = useSeats(subscriptionId, slot)
  return (
    <TermsRow
      name={addOn.name}
      source={source}
      kind={
        <KindCell
          label={`${periodLabel[feeBillingPeriod(addOn.period, addOn.fee)]} · Add-on`}
          fee={addOn.fee}
        />
      }
      value={
        <SubscriptionFeeDetail
          fee={addOn.fee}
          currency={currency}
          currentSlots={slot ? slotsValueQuery.data?.currentValue : undefined}
          isLoadingSlots={!!slot && slotsValueQuery.isLoading}
        />
      }
      action={
        slot && addOn.addOnId ? (
          <SeatActions
            slot={slot}
            target={{ addOnId: addOn.addOnId }}
            current={slotsValueQuery.data?.currentValue}
            loading={slotsValueQuery.isLoading}
            canManage={canManage}
            onUpdateSlot={onUpdateSlot}
            onViewTransactions={onViewTransactions}
          />
        ) : undefined
      }
    />
  )
}

/** A coupon redeemed before offers: those giving an offer are listed with the grants. */
const CouponRow = ({
  coupon,
  subscriptionId,
  currency,
  canManage,
}: {
  coupon: AppliedCouponDetailed
  subscriptionId: string
  currency: string
  canManage: boolean
}) => {
  const queryClient = useQueryClient()
  const showConfirmModal = useConfirmationModal()
  const code = coupon.coupon?.code ?? 'Coupon'
  const end = useMutation(endCouponRedemption, {
    onSuccess: async () => {
      await invalidateSubscriptionGrants(queryClient, subscriptionId)
      toast.success(`${code} ended`)
    },
    onError: error => toast.error(rpcErrorMessage(error, 'The coupon could not be ended')),
  })
  const couponId = coupon.coupon?.id
  const active = coupon.appliedCoupon?.isActive ?? false
  return (
    <TermsRow
      name={code}
      kind="Coupon"
      value={
        <span className="text-foreground">
          {coupon.appliedCoupon?.appliedAmount
            ? `${formatCurrencyNoRounding(coupon.appliedCoupon.appliedAmount, currency)} applied so far`
            : coupon.coupon?.description || '—'}
        </span>
      }
      action={
        !active ? (
          <Badge variant="secondary" size="sm">
            Ended
          </Badge>
        ) : canManage && couponId ? (
          <Button
            variant="ghost"
            size="sm"
            className="h-7 px-2"
            disabled={end.isPending}
            onClick={() =>
              showConfirmModal(
                () => end.mutate({ subscriptionId, couponId }),
                { header: 'End coupon', message: code },
                { buttonLabel: 'End' }
              )
            }
          >
            End
          </Button>
        ) : undefined
      }
    />
  )
}

/**
 * What the subscription bills today, in the phase it is in: components, add-ons, coupons and,
 * with a minimum, the contract terms. Each row says where its price comes from once any is not
 * as sold.
 */
export const SubscriptionPricingTerms = ({
  details,
  isFreePlan,
  canManage,
  contractTerm,
  paymentTerms,
  currentPhase,
  onAmend,
  onUpdateSlot,
  onViewTransactions,
}: {
  details: SubscriptionDetails
  isFreePlan: boolean
  canManage: boolean
  contractTerm?: string
  paymentTerms: ReactNode
  currentPhase?: CurrentPhase
  onAmend?: () => void
  onUpdateSlot: (data: SlotUpdateData) => void
  onViewTransactions: (ledger: SeatLedger) => void
}) => {
  const subscription = details.subscription
  if (!subscription) return null
  const currency = subscription.currency
  const coupons = details.appliedCoupons.filter(coupon => !coupon.inGrants)
  const empty =
    details.priceComponents.length === 0 &&
    details.addOns.length === 0 &&
    coupons.length === 0 &&
    !details.minimumCommitment
  const sources = chargeSourceLabels([
    ...details.priceComponents.map(component => component.source),
    ...details.addOns.map(addOn => addOn.source),
  ])

  return (
    <SubscriptionSectionCard
      title="Pricing today"
      subtitle={currentPhase && phaseHeading(currentPhase)}
      aside={
        onAmend && (
          <Button size="sm" variant="secondary" onClick={onAmend}>
            Amend
          </Button>
        )
      }
    >
      <div className="divide-y divide-border px-6 py-1.5">
        {empty && (
          <p className="py-2.5 text-sm text-muted-foreground">
            {isFreePlan ? 'Free plan · no charges' : 'No charges'}
          </p>
        )}
        {details.priceComponents.map((component, i) => (
          <PriceComponentRow
            key={component.id}
            component={component}
            source={sources[i]}
            subscriptionId={subscription.id}
            currency={currency}
            canManage={canManage}
            onUpdateSlot={onUpdateSlot}
            onViewTransactions={onViewTransactions}
          />
        ))}
        {details.addOns.map((addOn, i) => (
          <AddOnRow
            key={addOn.id || i}
            addOn={addOn}
            source={sources[details.priceComponents.length + i]}
            subscriptionId={subscription.id}
            currency={currency}
            canManage={canManage}
            onUpdateSlot={onUpdateSlot}
            onViewTransactions={onViewTransactions}
          />
        ))}
        {coupons.map((coupon, i) => (
          <CouponRow
            key={coupon.appliedCoupon?.id || coupon.coupon?.id || i}
            coupon={coupon}
            subscriptionId={subscription.id}
            currency={currency}
            canManage={canManage}
          />
        ))}
      </div>
      {details.minimumCommitment && (
        <div className="border-t border-border px-6 pb-1.5 pt-3">
          <div className="text-xs font-medium text-muted-foreground">Contract terms</div>
          <div className="divide-y divide-border">
            <div className="py-2.5">
              <SubscriptionMinimumCommitment
                planVersionId={subscription.planVersionId}
                currency={currency}
                minimum={details.minimumCommitment}
              />
            </div>
            {contractTerm && <TermsRow name="Contract term" value={contractTerm} />}
            <TermsRow name="Payment terms" value={paymentTerms} />
          </div>
        </div>
      )}
    </SubscriptionSectionCard>
  )
}
