import { atom } from 'jotai'
import { atomWithReset } from 'jotai/utils'

import { formDataToPrice } from '@/features/pricing'
import { mapDatev2 } from '@/lib/mapping'
import { dayToPickerDate } from '@/lib/utils/date'
import { trialInDays } from '@/pages/tenants/subscription/create/trial'
import { MinimumCommitment } from '@/rpc/api/plans/v1/models_pb'
import { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'
import { ActivationCondition } from '@/rpc/api/subscriptions/v1/models_pb'

import type { PhaseFigure } from '@/edition/types'
import type { GrantDraft } from '@/features/entitlements/rows/grantDraft'
import type { ComponentFeeType } from '@/features/pricing'
import type { StartOfferMode, TrialEnd, TrialMode } from '@/pages/tenants/subscription/create/trial'
import type { PriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'
import type { Price } from '@/rpc/api/prices/v1/models_pb'
import type { PortalAssignmentSchema } from '@/rpc/api/selfserve/v1/policy_pb'
import type { PlanPhaseTemplateSchema, QuoteTerm } from '@/rpc/api/subscriptionphases/v1/models_pb'
import type { MessageInitShape } from '@bufbuild/protobuf'

export type PaymentMethodsConfigType = 'online' | 'bankTransfer' | 'external'

// Component configuration types
// A plan charge's cadence is its option's (`CreateSubscriptionState.option`), not chosen per charge.
export interface ComponentParameterization {
  componentId: string
  initialSlotCount?: number
  committedCapacity?: bigint
}

export interface ComponentOverride {
  componentId: string
  name: string
  feeType: ComponentFeeType
  formData: Record<string, unknown>
  productId?: string
  /** An existing price of the product, billed as it is (`formData` holds its values). */
  priceId?: string
}

export interface ExtraComponent {
  name: string
  description?: string
  feeType: ComponentFeeType
  formData: Record<string, unknown>
  productId?: string
  /** An existing price of `productId`, billed as it is (`formData` holds its values). */
  priceId?: string
}

/** An add-on's own price for this subscription: a new price of its product. */
export interface AddOnPriceOverride {
  name: string
  feeType: ComponentFeeType
  formData: Record<string, unknown>
}

export interface CreateSubscriptionAddOn {
  addOnId: string
  quantity?: number
  parameterization?: {
    initialSlotCount?: number
    billingPeriod?: BillingPeriod
    committedCapacity?: bigint
  }
  /** In place of its catalog price (and of `parameterization`). */
  priceOverride?: AddOnPriceOverride
}

export interface CreateSubscriptionCoupon {
  couponId: string
}

/**
 * The prices a subscription or quote will bill: the plan's components (as bought in its option, see
 * `inOption`) minus the removed ones, with overrides applied, plus extras and the add-ons' prices.
 */
export const effectiveSubscriptionPrices = (
  planComponents: PriceComponent[],
  components: Pick<
    CreateSubscriptionState['components'],
    'removed' | 'parameterized' | 'overridden' | 'extra'
  >,
  addOnPrices: (Price | undefined)[],
  currency: string
): Price[] => {
  const fromForm = (c: { feeType: ComponentFeeType; formData: Record<string, unknown> }) => {
    try {
      return [formDataToPrice(c.feeType, c.formData, currency)]
    } catch {
      return []
    }
  }
  const planPrices = planComponents
    .filter(pc => !components.removed.includes(pc.id))
    .flatMap(pc => {
      const override = components.overridden.find(o => o.componentId === pc.id)
      if (override) return fromForm(override)
      // The one price the server resolves (`select_price`): narrowed by the chosen capacity;
      // still ambiguous, the component is not resolvable yet and counts for nothing.
      const params = components.parameterized.find(p => p.componentId === pc.id)
      const candidates = pc.prices.filter(
        p =>
          params?.committedCapacity === undefined ||
          p.pricing.case !== 'capacityPricing' ||
          p.pricing.value.included === params.committedCapacity
      )
      return candidates.length === 1 ? candidates : []
    })
  return [
    ...planPrices,
    ...components.extra.flatMap(fromForm),
    ...addOnPrices.filter((p): p is Price => p !== undefined),
  ]
}

const positive = (amount: string) => !(Number(amount) <= 0)

/** Whether a price can bill anything, its quantity unread and usage counted (`Pricing::charges`). */
export const priceCharges = (price: Price): boolean => {
  const pricing = price.pricing
  switch (pricing.case) {
    case 'ratePricing':
      return positive(pricing.value.rate)
    case 'slotPricing':
      return !!pricing.value.model || positive(pricing.value.unitRate)
    case 'capacityPricing':
      return positive(pricing.value.rate) || positive(pricing.value.overageRate)
    case 'extraRecurringPricing':
    case 'oneTimePricing':
      return !!pricing.value.model || positive(pricing.value.unitPrice)
    case 'creditPricing':
      return positive(pricing.value.unitPrice)
    default:
      return true
  }
}

/**
 * Every price the subscription may bill, undefined where unknown: the kept plan charges (all
 * their prices, before one is resolved), the overrides, the extras and the add-ons.
 */
export const soldPrices = (
  planComponents: PriceComponent[],
  components: Pick<CreateSubscriptionState['components'], 'removed' | 'overridden' | 'extra'>,
  addOns: { price?: Price; priceOverride?: AddOnPriceOverride }[],
  currency: string
): (Price | undefined)[] => {
  const fromForm = (c: { feeType: ComponentFeeType; formData: Record<string, unknown> }) => {
    try {
      return formDataToPrice(c.feeType, c.formData, currency)
    } catch {
      return undefined
    }
  }
  return [
    ...planComponents
      .filter(pc => !components.removed.includes(pc.id))
      .flatMap(pc => {
        const override = components.overridden.find(o => o.componentId === pc.id)
        return override ? [fromForm(override)] : pc.prices
      }),
    ...components.extra.map(fromForm),
    ...addOns.map(a => (a.priceOverride ? fromForm(a.priceOverride) : a.price)),
  ]
}

/** Nothing charged (the server's `charges_nothing`): a customer needs no payment method. */
export const chargesNothing = (prices: (Price | undefined)[]) =>
  prices.every(p => p !== undefined && !priceCharges(p))

/** Nothing charged and no credit granted: its periods write no invoice (R-104). */
export const billsNothing = (prices: (Price | undefined)[]) =>
  chargesNothing(prices) && prices.every(p => p?.pricing.case !== 'creditPricing')

export interface CreateSubscriptionState {
  // Basic info
  customerId?: string
  planVersionId?: string
  // The plan option bought (its alias); unset: the default one sold in the customer's currency.
  option?: string
  /** For a customer without a currency: the one chosen, which it adopts once billed. */
  currency?: string

  // Timing & billing
  startDate: Date
  /** Starts on the customer's today, which the server decides: sent without a start date. */
  startsToday: boolean
  endDate?: Date
  // The day of the month periods start on (1-31); unset: the billing start's anniversary.
  billingDayAnchor?: number
  /** The plan's start offer, none, or a catalog offer in its place. */
  startOfferMode: StartOfferMode
  startOfferId?: string
  /** The start offer's trial, none, or one of its own (days or an end date). */
  trialMode: TrialMode
  trialDuration?: number
  trialUntil?: Date
  /** A trial of its own: THIS_PLAN or the plan whose features it gives. */
  trialFeaturesOf?: string
  /** A trial of its own's end; unset: the chosen offer's trial's. */
  trialEnd?: TrialEnd

  // Advanced settings
  activationCondition: ActivationCondition
  paymentMethodsType: PaymentMethodsConfigType
  // Online: each method on unless turned off (both on: the invoicing entity's, as they change).
  cardEnabled: boolean
  directDebitEnabled: boolean
  // Bank transfer: unset, the invoicing entity's account.
  bankAccountId?: string
  // Unset unless typed in: the server then applies its default (due on receipt when selling credit).
  netTerms?: number
  invoiceMemo?: string
  purchaseOrder?: string
  // The stored resource the subscription is for; unset for the whole customer.
  resourceId?: string
  autoAdvanceInvoices: boolean
  chargeAutomatically: boolean
  skipPastInvoices: boolean

  // JSON-serializable custom property values keyed by definition key.
  customProperties?: Record<string, unknown>

  // Components configuration
  components: {
    parameterized: ComponentParameterization[]
    overridden: ComponentOverride[]
    extra: ExtraComponent[]
    removed: string[]
  }

  // Add-ons & coupons
  addOns: CreateSubscriptionAddOn[]
  coupons: CreateSubscriptionCoupon[]

  // Entitlements
  entitlements: GrantDraft[]

  // Optional operator-set minimum-commitment override applied at creation.
  minimumOverride?: MinimumCommitment
  // Drop the plan's minimum-commitment floor for this subscription (only when no override is set).
  dropMinimum?: boolean

  // Phases in place of the plan version's template (Enterprise); unset: the template.
  phases?: MessageInitShape<typeof PlanPhaseTemplateSchema>[]

  // A contract term in place of the plan version's default (Enterprise); unset: the default,
  // without `term`: none.
  term?: { term?: QuoteTerm }

  // Its own portal policy and changes over it (Enterprise); unset: its plan's, as nothing was changed.
  portal?: MessageInitShape<typeof PortalAssignmentSchema>
}

export const createSubscriptionAtom = atomWithReset<CreateSubscriptionState>({
  customerId: undefined,
  planVersionId: undefined,
  option: undefined,
  currency: undefined,

  startDate: new Date(),
  startsToday: true,
  endDate: undefined,
  billingDayAnchor: undefined,
  startOfferMode: 'plan',
  startOfferId: undefined,
  trialMode: 'plan',
  trialDuration: undefined,
  trialUntil: undefined,
  trialFeaturesOf: undefined,
  trialEnd: undefined,

  activationCondition: ActivationCondition.ON_START,
  paymentMethodsType: 'online',
  cardEnabled: true,
  directDebitEnabled: true,
  bankAccountId: undefined,
  netTerms: undefined,
  invoiceMemo: undefined,
  purchaseOrder: undefined,
  resourceId: undefined,
  autoAdvanceInvoices: true,
  chargeAutomatically: true,
  skipPastInvoices: false,
  customProperties: undefined,

  components: {
    parameterized: [],
    overridden: [],
    extra: [],
    removed: [],
  },

  addOns: [],
  coupons: [],
  entitlements: [],
  minimumOverride: undefined,
  dropMinimum: false,
  phases: undefined,
  term: undefined,
  portal: undefined,
})

/** A resource only belongs to its customer: the URL's goes with the URL's customer, and switching
 * customers drops it. */
export const resourceFor = (
  customerId: string,
  state: { customerId?: string; resourceId?: string },
  customerIdFromUrl: string | null,
  resourceIdFromUrl: string | null
): string | undefined => {
  if (state.customerId && customerId === state.customerId) return state.resourceId
  return customerId === customerIdFromUrl ? (resourceIdFromUrl ?? undefined) : undefined
}

/**
 * When it starts, as picked. Off its start date it starts once paid or activated: a trial of its
 * own keeps the days it had up to its end date, counted from that day. `today` is the customer's,
 * unknown until the customer has loaded.
 */
export const withStart = (
  prev: CreateSubscriptionState,
  patch: { startDate?: Date; activationCondition: ActivationCondition },
  today: string | undefined
): CreateSubscriptionState => {
  const next = {
    ...prev,
    ...patch,
    startsToday: patch.startDate ? mapDatev2(patch.startDate) === today : prev.startsToday,
  }
  return patch.activationCondition === ActivationCondition.ON_START
    ? next
    : trialInDays(next, prev.startDate)
}

/** While it starts today, its start date shown is the customer's today. */
export const withCustomerToday = (
  prev: CreateSubscriptionState,
  today: string
): CreateSubscriptionState =>
  prev.startsToday && mapDatev2(prev.startDate) !== today
    ? { ...prev, startDate: dayToPickerDate(today) }
    : prev

/** What each phase bills a month, as the phases module reads them; none without it. */
export const phaseFiguresAtom = atom<PhaseFigure[] | undefined>(undefined)
