import { create } from '@bufbuild/protobuf'
import { parseISO } from 'date-fns'

import { parseCustomProperties } from '@/features/customproperties/CustomPropertiesFields'
import { hasTerm, optionCell } from '@/features/plans/currencies/priceCells'
import { feeTypeFromPrice } from '@/features/pricing'
import { buildDefaults } from '@/features/pricing/formData'
import { addOnParameterization, addOnPriceIn } from '@/features/pricing/lines/addOnPrice'
import { emptyExtras, extrasOfQuote } from '@/features/quotes/editor/quoteExtras'
import { emptySchedule, scheduleOfQuote } from '@/features/quotes/editor/quoteSchedule'
import { emptyQuoteV2State, quoteToV2State } from '@/features/quotes/editor/quoteV2'
import { trialEndToForm } from '@/features/quotes/quoteTrial'
import { paymentChoiceOf } from '@/features/subscriptions/paymentMethods'
import { byPosition, optionHandle } from '@/features/subscriptions/pricecomponents/planOption'
import { customerDay } from '@/lib/utils/customerDay'
import {
  ComponentOverride,
  ComponentParameterization,
  ExtraComponent,
} from '@/pages/tenants/subscription/create/state'
import {
  FeeStructure_BillingType,
  PriceCreditUnitSchema,
  PriceSchema,
} from '@/rpc/api/prices/v1/models_pb'
import { QuoteOfferSchema } from '@/rpc/api/quotes/v1/models_pb'
import { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'
import {
  ActivationCondition,
  SubscriptionFeeBillingPeriod,
} from '@/rpc/api/subscriptions/v1/models_pb'

import type { GrantDraft } from '@/features/entitlements/rows/grantDraft'
import type { AddOnSelection } from '@/features/pricing/lines/addOnPrice'
import type { QuoteExtras } from '@/features/quotes/editor/quoteExtras'
import type { QuoteFormValues } from '@/features/quotes/editor/quoteFormSchema'
import type { QuoteScheduleState } from '@/features/quotes/editor/quoteSchedule'
import type { QuoteV2State } from '@/features/quotes/editor/quoteV2'
import type {
  PriceComponentsState,
  UsageExampleEntry,
} from '@/features/subscriptions/pricecomponents/PriceComponentsLogic'
import type { AddOn } from '@/rpc/api/addons/v1/models_pb'
import type { MinimumCommitment, PlanOption } from '@/rpc/api/plans/v1/models_pb'
import type { PriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'
import type { Price } from '@/rpc/api/prices/v1/models_pb'
import type {
  DetailedQuote,
  QuoteAddOn,
  QuoteComponent,
  QuoteOffer,
  QuoteOfferView,
} from '@/rpc/api/quotes/v1/models_pb'
import type { SubscriptionFee } from '@/rpc/api/subscriptions/v1/models_pb'

const toBillingPeriod = (period: SubscriptionFeeBillingPeriod): BillingPeriod => {
  switch (period) {
    case SubscriptionFeeBillingPeriod.QUARTERLY:
      return BillingPeriod.QUARTERLY
    case SubscriptionFeeBillingPeriod.SEMIANNUAL:
      return BillingPeriod.SEMIANNUAL
    case SubscriptionFeeBillingPeriod.YEARLY:
      return BillingPeriod.ANNUAL
    default:
      return BillingPeriod.MONTHLY
  }
}

export function subscriptionFeeToPrice(
  fee: SubscriptionFee | undefined,
  period: SubscriptionFeeBillingPeriod
): Price | undefined {
  const cadence = toBillingPeriod(period)
  switch (fee?.fee.case) {
    case 'rate':
      return create(PriceSchema, {
        cadence,
        pricing: { case: 'ratePricing', value: { rate: fee.fee.value.rate } },
      })
    case 'slot':
      return create(PriceSchema, {
        cadence,
        pricing: {
          case: 'slotPricing',
          value: {
            unitRate: fee.fee.value.unitRate,
            minSlots: fee.fee.value.minSlots,
            maxSlots: fee.fee.value.maxSlots,
            model: fee.fee.value.model,
          },
        },
      })
    case 'capacity':
      return create(PriceSchema, {
        cadence,
        pricing: {
          case: 'capacityPricing',
          value: {
            rate: fee.fee.value.rate,
            included: fee.fee.value.included,
            overageRate: fee.fee.value.overageRate,
          },
        },
      })
    case 'usage':
      return create(PriceSchema, {
        cadence,
        pricing: { case: 'usagePricing', value: { model: fee.fee.value.model } },
      })
    case 'recurring':
      return create(PriceSchema, {
        cadence,
        pricing: {
          case: 'extraRecurringPricing',
          value: {
            unitPrice: fee.fee.value.rate,
            quantity: fee.fee.value.quantity,
            model: fee.fee.value.model,
          },
        },
      })
    case 'oneTime':
      return create(PriceSchema, {
        cadence,
        pricing: {
          case: 'oneTimePricing',
          value: {
            unitPrice: fee.fee.value.rate,
            quantity: fee.fee.value.quantity,
            model: fee.fee.value.model,
          },
        },
      })
    // A fee keeps no expiry nor paid-for products: its price is read instead when there is one.
    case 'credit':
      return create(PriceSchema, {
        cadence,
        pricing: {
          case: 'creditPricing',
          value: {
            unitPrice: fee.fee.value.rate,
            quantity: fee.fee.value.quantity,
            creditAmount: fee.fee.value.creditAmount,
            rollover: fee.fee.value.rollover,
            once: fee.fee.value.once,
            creditUnitId: fee.creditUnit?.creditUnitId,
          },
        },
      })
    default:
      return undefined
  }
}

// Fields that live on the product (fee structure) rather than the price, needed to recreate an
// inline extra fee.
const structuralFormData = (fee: SubscriptionFee | undefined): Record<string, unknown> => {
  switch (fee?.fee.case) {
    case 'usage':
      return { metricId: fee.fee.value.metricId }
    case 'capacity':
      return { metricId: fee.fee.value.metricId }
    case 'slot':
      return {
        slotUnitName: fee.fee.value.unit,
        quantityId: fee.fee.value.quantityId,
        upgradePolicy: 'PRORATED',
        downgradePolicy: 'REMOVE_AT_END_OF_PERIOD',
        minimumCount: fee.fee.value.minSlots,
      }
    case 'recurring':
      return {
        billingType:
          fee.fee.value.billingType === FeeStructure_BillingType.ADVANCE ? 'ADVANCE' : 'ARREAR',
      }
    default:
      return {}
  }
}

const toParameterization = (
  component: QuoteComponent,
  planComponent: PriceComponent
): ComponentParameterization | undefined => {
  const fee = component.fee?.fee
  const param: ComponentParameterization = { componentId: planComponent.id }

  if (fee?.case === 'slot') param.initialSlotCount = fee.value.initialSlots
  // Levels, not prices: each option prices the same level apart.
  const levels = new Set(
    planComponent.prices.flatMap(p =>
      p.pricing.case === 'capacityPricing' ? [p.pricing.value.included] : []
    )
  )
  if (fee?.case === 'capacity' && levels.size > 1) {
    param.committedCapacity = fee.value.included
  }

  const { componentId: _, ...values } = param
  return Object.values(values).some(v => v !== undefined) ? param : undefined
}

/**
 * A quote read back names no option: the one whose cells bill its plan lines on their stored
 * periods, else none (the editor then shows the default one sold in the quote's currency).
 */
export const quotedOption = (
  quote: DetailedQuote,
  planComponents: PriceComponent[],
  options: PlanOption[]
): string | undefined => {
  const currency = quote.quote?.currency
  if (!currency || options.length < 2) return undefined
  const lines = quote.components.flatMap(c => {
    const planComponent = planComponents.find(pc => pc.id === c.priceComponentId)
    return planComponent && !c.isOverride && c.period !== SubscriptionFeeBillingPeriod.ONE_TIME
      ? [{ planComponent, cadence: toBillingPeriod(c.period) }]
      : []
  })
  const match = byPosition(options).find(option =>
    lines.every(({ planComponent, cadence }) =>
      optionCell(planComponent, option.id, currency).some(p => !hasTerm(p) || p.cadence === cadence)
    )
  )
  return match && optionHandle(match)
}

export function quoteToPriceComponentsState(
  quote: DetailedQuote,
  planComponents: PriceComponent[],
  options: PlanOption[] = []
): PriceComponentsState {
  const parameterized: ComponentParameterization[] = []
  const overridden: ComponentOverride[] = []
  const extra: ExtraComponent[] = []
  const usageExamples: UsageExampleEntry[] = []

  for (const component of quote.components) {
    const planComponent = planComponents.find(pc => pc.id === component.priceComponentId)
    // The stored fee of a discounted line is the net one; the editor reapplies the discount.
    const listFee =
      component.discountPercent && component.listFee ? component.listFee : component.fee
    const price = subscriptionFeeToPrice(listFee, component.period)

    if (component.exampleUsageQuantity) {
      usageExamples.push(
        planComponent
          ? { componentId: planComponent.id, quantity: component.exampleUsageQuantity }
          : { name: component.name, quantity: component.exampleUsageQuantity }
      )
    }

    if (planComponent && component.isOverride && price) {
      const feeType = feeTypeFromPrice(price)
      overridden.push({
        componentId: planComponent.id,
        name: component.name,
        feeType,
        formData: buildDefaults(feeType, price, true),
        productId: component.productId,
      })
      // A custom seat price keeps its seat count beside it, as the editor sets it.
      if (listFee?.fee.case === 'slot') {
        parameterized.push({
          componentId: planComponent.id,
          initialSlotCount: listFee.fee.value.initialSlots,
        })
      }
    } else if (planComponent) {
      const param = toParameterization(component, planComponent)
      if (param) parameterized.push(param)
    } else if (price) {
      const feeType = feeTypeFromPrice(price)
      extra.push({
        name: component.name,
        feeType,
        formData: { ...structuralFormData(listFee), ...buildDefaults(feeType, price) },
        productId: component.productId,
      })
    }
  }

  const keptIds = new Set(quote.components.map(c => c.priceComponentId).filter(Boolean))

  return {
    option: quotedOption(quote, planComponents, options),
    components: {
      removed: planComponents.filter(pc => !keptIds.has(pc.id)).map(pc => pc.id),
      parameterized,
      overridden,
      extra,
      usageExamples,
    },
  }
}

/** The price a stored fee bills, in its credit unit when it has one. */
const storedPrice = (
  fee: SubscriptionFee | undefined,
  period: SubscriptionFeeBillingPeriod
): Price | undefined => {
  const price = subscriptionFeeToPrice(fee, period)
  const unit = fee?.creditUnit
  if (
    price &&
    unit &&
    (price.pricing.case === 'usagePricing' || price.pricing.case === 'capacityPricing')
  )
    price.creditUnit = create(PriceCreditUnitSchema, {
      creditUnitId: unit.creditUnitId,
      rate: unit.rate ?? '',
    })
  return price
}

const CADENCES = [
  BillingPeriod.MONTHLY,
  BillingPeriod.QUARTERLY,
  BillingPeriod.SEMIANNUAL,
  BillingPeriod.ANNUAL,
]

/** The cadence the server quotes an add-on on when none is asked: its plan lines' shortest. */
export const quotedAddOnTerm = (quote: DetailedQuote): BillingPeriod | undefined => {
  const periods = new Set(
    quote.components
      .filter(c => c.period !== SubscriptionFeeBillingPeriod.ONE_TIME)
      .map(c => toBillingPeriod(c.period))
  )
  return CADENCES.find(cadence => periods.has(cadence))
}

/**
 * An add-on read back from a quote, as the editor sends it again: on the add-on's price the
 * plan's cadence picks, as listed; on another of its prices, that price's cadence; at a price of
 * its own (or one the add-on no longer sells), that price, so a save keeps what was quoted. A
 * seat add-on keeps its seats.
 */
export const quoteAddOnToSelection = (
  line: QuoteAddOn,
  addOn: AddOn | undefined,
  currency: string,
  term: BillingPeriod | undefined,
  /** The quote's own prices: a custom price is edited from it as it was made. */
  ownPrices: Price[] = []
): AddOnSelection => {
  const selection: AddOnSelection = { addOnId: line.addOnId, quantity: line.quantity }
  if (!addOn) return selection
  const seats = line.fee?.fee.case === 'slot' ? line.fee.fee.value.initialSlots : undefined
  const withSeats = (s: AddOnSelection): AddOnSelection =>
    seats === undefined
      ? s
      : { ...s, parameterization: addOnParameterization(s.parameterization?.billingPeriod, seats) }

  if (!line.customPrice) {
    // Stored before quotes kept their prices: the catalog's, as it was then sent.
    if (!line.priceId) return withSeats(selection)
    const all = addOn.prices.length ? addOn.prices : addOn.price ? [addOn.price] : []
    const catalog = all.find(p => p.id === line.priceId && !p.archivedAt)
    if (catalog)
      return withSeats(
        catalog.id === addOnPriceIn(addOn, currency, term)?.id
          ? selection
          : { ...selection, parameterization: { billingPeriod: catalog.cadence } }
      )
  }

  // Its own price, or a catalog one archived or taken off the add-on: kept as quoted.
  const fee = line.discountPercent && line.listFee ? line.listFee : line.fee
  const price =
    (line.customPrice ? ownPrices.find(p => p.id === line.priceId) : undefined) ??
    storedPrice(fee, line.period)
  if (!price) return withSeats(selection)
  const feeType = feeTypeFromPrice(price)
  return withSeats({
    ...selection,
    priceOverride: { name: line.name, feeType, formData: buildDefaults(feeType, price, true) },
  })
}

const activationConditionToString = (
  condition: ActivationCondition
): 'ON_START' | 'ON_CHECKOUT' | 'MANUAL' => {
  switch (condition) {
    case ActivationCondition.ON_CHECKOUT:
      return 'ON_CHECKOUT'
    case ActivationCondition.MANUAL:
      return 'MANUAL'
    default:
      return 'ON_START'
  }
}

const parseDate = (value?: string): Date | undefined => (value ? parseISO(value) : undefined)

/** A quote saved without an offer gives none; the editor's default for a new one is the plan's. */
export const quoteOfferToForm = (
  offer?: QuoteOfferView
): Pick<QuoteFormValues, 'offer' | 'offer_id'> => {
  const asked = offer?.asked?.asked
  switch (asked?.case) {
    case 'plan':
      return { offer: 'plan', offer_id: undefined }
    case 'offerId':
      return { offer: 'catalog', offer_id: asked.value }
    default:
      return { offer: 'none', offer_id: undefined }
  }
}

export function quoteToFormValues(detailed: DetailedQuote): Partial<QuoteFormValues> {
  const quote = detailed.quote
  const payment = paymentChoiceOf(quote?.paymentMethodsConfig)

  return {
    quote_number: quote?.quoteNumber ?? '',
    customer_id: quote?.customerId ?? '',
    plan_version_id: quote?.planVersionId ?? '',
    // One date starts the subscription and its billing.
    start_date: parseDate(quote?.startDate ?? quote?.billingStartDate),
    end_date: parseDate(quote?.endDate),
    trial_duration: quote?.trialDuration,
    trial_plan_id: quote?.trialPlanId,
    trial_end_action: trialEndToForm(quote?.trialEndAction),
    ...quoteOfferToForm(detailed.offer),
    billing_day_anchor: quote?.billingDayAnchor,
    expires_at: parseDate(customerDay(quote?.expiresAt) ?? quote?.validUntil),
    internal_notes: quote?.internalNotes,
    net_terms: quote?.netTerms,
    recipients: quote?.recipients.length
      ? quote.recipients.map(r => ({ name: r.name, email: r.email }))
      : [{ name: '', email: '' }],
    activation_condition: activationConditionToString(
      quote?.activationCondition ?? ActivationCondition.ON_START
    ),
    payment_methods_type: payment.paymentMethodsType,
    card_enabled: payment.cardEnabled,
    direct_debit_enabled: payment.directDebitEnabled,
    bank_account_id: payment.bankAccountId,
    auto_advance_invoices: quote?.autoAdvanceInvoices ?? true,
    charge_automatically: quote?.chargeAutomatically ?? true,
    invoice_memo: quote?.invoiceMemo,
    create_subscription_on_acceptance: quote?.createSubscriptionOnAcceptance ?? false,
    customProperties: parseCustomProperties(quote?.customProperties),
  }
}

/** Unset: the quote gives no offer (an update removes the one it asked). */
export const buildQuoteOffer = (
  offer: QuoteFormValues['offer'],
  offerId?: string
): QuoteOffer | undefined => {
  if (offer === 'plan') return create(QuoteOfferSchema, { asked: { case: 'plan', value: true } })
  if (offer === 'catalog' && offerId) {
    return create(QuoteOfferSchema, { asked: { case: 'offerId', value: offerId } })
  }
  return undefined
}

/** Everything the quote editor holds; also the payload of its autosaved drafts. */
export interface QuoteFormSeed {
  values: Partial<QuoteFormValues>
  priceComponents: PriceComponentsState
  addOns: AddOnSelection[]
  coupons: { couponId: string }[]
  minimumCommitment?: MinimumCommitment
  pendingEntitlements: GrantDraft[]
  v2: QuoteV2State
  resourceId?: string
  /** Unset: none loaded (a draft saved before), the quote keeps the stored one. */
  schedule?: QuoteScheduleState
  /** Unset: none loaded (a draft saved before), the editor keeps what it holds. */
  extras?: QuoteExtras
}

export function quoteToFormSeed(
  quote: DetailedQuote,
  planComponents: PriceComponent[],
  options: PlanOption[] = [],
  /** The add-ons of the quote's plan version: the catalog prices its lines are bought on. */
  addOns: AddOn[] = [],
  /** The prices of its add-ons' products: a line's own price is edited from it. */
  ownPrices: Price[] = []
): QuoteFormSeed {
  const currency = quote.quote?.currency ?? ''
  const term = quotedAddOnTerm(quote)
  return {
    values: quoteToFormValues(quote),
    priceComponents: quoteToPriceComponentsState(quote, planComponents, options),
    addOns: quote.addOns.map(line =>
      quoteAddOnToSelection(
        line,
        addOns.find(a => a.id === line.addOnId),
        currency,
        term,
        ownPrices
      )
    ),
    coupons: quote.coupons.map(c => ({ couponId: c.couponId })),
    minimumCommitment: quote.minimumCommitment,
    pendingEntitlements: [],
    v2: quoteToV2State(quote),
    resourceId: quote.quote?.resourceId,
    schedule: scheduleOfQuote(quote),
    extras: extrasOfQuote(quote),
  }
}

export const emptyPriceComponentsState = (): PriceComponentsState => ({
  components: {
    removed: [],
    parameterized: [],
    overridden: [],
    extra: [],
    usageExamples: [],
  },
})

export const emptyQuoteFormSeed = (values: Partial<QuoteFormValues>): QuoteFormSeed => ({
  values,
  priceComponents: emptyPriceComponentsState(),
  addOns: [],
  coupons: [],
  pendingEntitlements: [],
  v2: emptyQuoteV2State(),
  schedule: emptySchedule(),
  extras: emptyExtras(),
})
