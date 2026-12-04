import { create } from '@bufbuild/protobuf'

import { serializeCustomProperties } from '@/features/customproperties/CustomPropertiesFields'
import {
  buildExistingProductRef,
  buildFeeStructure,
  buildNewProductRef,
  buildPriceInputs,
  existingPriceEntries,
  toPricingTypeFromFeeType,
  wrapAsNewPriceEntries,
} from '@/features/pricing'
import { addOnPurchase } from '@/features/pricing/lines/addOnPurchase'
import { extrasToProto } from '@/features/quotes/editor/quoteExtras'
import { filledRecipients } from '@/features/quotes/editor/quoteFormSchema'
import { scheduleRules, scheduleToProto } from '@/features/quotes/editor/quoteSchedule'
import { v2ToCreateQuote } from '@/features/quotes/editor/quoteV2'
import { buildQuoteOffer } from '@/features/quotes/quoteFormSeed'
import { trialEndToProto } from '@/features/quotes/quoteTrial'
import { paymentMethodsConfigOf } from '@/features/subscriptions/paymentMethods'
import { mapDatev2 } from '@/lib/mapping'
import {
  CreateQuoteCouponSchema,
  CreateQuoteCouponsSchema,
  CreateQuoteSchema,
  QuoteUsageExampleSchema,
} from '@/rpc/api/quotes/v1/models_pb'
import {
  ActivationCondition,
  CreateSubscriptionAddOnsSchema,
  CreateSubscriptionComponentsSchema,
  CreateSubscriptionComponents_ComponentOverrideSchema,
  CreateSubscriptionComponents_ExtraComponentSchema,
} from '@/rpc/api/subscriptions/v1/models_pb'

import type { AddOnSelection } from '@/features/pricing/lines/addOnPrice'
import type { QuoteExtras } from '@/features/quotes/editor/quoteExtras'
import type { QuoteFormValues } from '@/features/quotes/editor/quoteFormSchema'
import type { QuoteScheduleState } from '@/features/quotes/editor/quoteSchedule'
import type { EditorLine, QuoteV2State } from '@/features/quotes/editor/quoteV2'
import type { PriceComponentsState } from '@/features/subscriptions/pricecomponents/PriceComponentsLogic'
import type { EntitlementSpec } from '@/rpc/api/entitlements/v1/models_pb'
import type { MinimumCommitment } from '@/rpc/api/plans/v1/models_pb'
import type { CreateQuote } from '@/rpc/api/quotes/v1/models_pb'

const activationConditionFromString = (
  condition: QuoteFormValues['activation_condition']
): ActivationCondition => {
  switch (condition) {
    case 'ON_CHECKOUT':
      return ActivationCondition.ON_CHECKOUT
    case 'MANUAL':
      return ActivationCondition.MANUAL
    default:
      return ActivationCondition.ON_START
  }
}

export interface QuoteEditorPayload {
  values: QuoteFormValues
  currency: string
  /** The plan option quoted (its alias), as the lines show it. */
  option?: string
  pricing: PriceComponentsState
  addOns: AddOnSelection[]
  coupons: { couponId: string }[]
  minimumOverride?: MinimumCommitment
  v2: QuoteV2State
  orderedLines: EditorLine[]
  entitlements: EntitlementSpec[]
  /** A stored resource of the customer the subscription will be for. */
  resourceId?: string
  /** Unset: the stored schedule is kept. */
  schedule?: QuoteScheduleState
  /** Unset: the stored payment schedule and agreement are kept (a template has none). */
  extras?: QuoteExtras
  /** An edited quote's, as loaded: only what changed from them is sent. */
  storedExtras?: QuoteExtras
}

/** The `CreateQuote` of the editor state: what Create, Update and the totals preview send. */
export function buildCreateQuote({
  values: data,
  currency,
  option,
  pricing,
  addOns,
  coupons,
  minimumOverride,
  v2,
  orderedLines,
  entitlements,
  resourceId,
  schedule,
  extras,
  storedExtras,
}: QuoteEditorPayload): CreateQuote {
  const { parameterized, overridden, extra, removed, usageExamples } = pricing.components

  const components = create(CreateSubscriptionComponentsSchema, {
    // A draft saved before options may still carry a per-charge `billingPeriod`: the option rules.
    // A seat count beside a custom price is sent too: the override takes it.
    parameterizedComponents: parameterized.map(p => ({
      componentId: p.componentId,
      initialSlotCount: p.initialSlotCount,
      committedCapacity: p.committedCapacity,
    })),
    overriddenComponents: overridden.map(c => {
      const pricingType = toPricingTypeFromFeeType(
        c.feeType,
        c.formData.usageModel as string | undefined
      )
      return create(CreateSubscriptionComponents_ComponentOverrideSchema, {
        componentId: c.componentId,
        name: c.name,
        // A price picked from the product's catalog is quoted as it is.
        price: c.priceId
          ? existingPriceEntries([c.priceId])[0]
          : wrapAsNewPriceEntries(
              buildPriceInputs(pricingType, c.formData as Record<string, unknown>, currency)
            )[0],
      })
    }),
    extraComponents: extra.map(c => {
      const pricingType = toPricingTypeFromFeeType(
        c.feeType,
        c.formData.usageModel as string | undefined
      )
      return create(CreateSubscriptionComponents_ExtraComponentSchema, {
        name: c.name,
        product: c.productId ? buildExistingProductRef(c.productId) : buildNewProductRef(c.name),
        feeStructure: buildFeeStructure(c.feeType, c.formData as Record<string, unknown>),
        price:
          c.priceId && c.productId
            ? existingPriceEntries([c.priceId])[0]
            : wrapAsNewPriceEntries(
                buildPriceInputs(pricingType, c.formData as Record<string, unknown>, currency)
              )[0],
      })
    }),
    removeComponents: removed,
  })

  const start = data.start_date ?? data.billing_start_date
  const expires = data.expires_at ?? data.valid_until
  const rules = scheduleRules(schedule)

  return create(CreateQuoteSchema, {
    quoteNumber: data.quote_number?.trim() || undefined,
    planVersionId: data.plan_version_id,
    customerId: data.customer_id,
    currency,
    option,
    startDate: start ? mapDatev2(start) : undefined,
    billingStartDate: start ? mapDatev2(start) : undefined,
    endDate: data.end_date && !rules.endsWithTerm ? mapDatev2(data.end_date) : undefined,
    trialDuration: data.trial_duration,
    trialPlanId: data.trial_duration ? data.trial_plan_id : undefined,
    trialEndAction: trialEndToProto(data.trial_duration, data.trial_end_action),
    offer: buildQuoteOffer(data.offer, data.offer_id),
    billingDayAnchor: rules.renewsOnStartDay ? undefined : data.billing_day_anchor,
    expiresAt: expires ? mapDatev2(expires) : undefined,
    internalNotes: data.internal_notes,
    netTerms: data.net_terms,
    activationCondition: activationConditionFromString(data.activation_condition),
    // The whole config, card, direct debit and bank account included: an update replaces it.
    paymentMethodsConfig: paymentMethodsConfigOf({
      paymentMethodsType: data.payment_methods_type,
      cardEnabled: data.card_enabled,
      directDebitEnabled: data.direct_debit_enabled,
      bankAccountId: data.bank_account_id,
    }),
    autoAdvanceInvoices: data.auto_advance_invoices,
    chargeAutomatically: data.charge_automatically,
    invoiceMemo: data.invoice_memo,
    createSubscriptionOnAcceptance: data.create_subscription_on_acceptance,
    customProperties: serializeCustomProperties(data.customProperties),
    recipients: filledRecipients(data.recipients),
    components,
    addOns: create(CreateSubscriptionAddOnsSchema, {
      addOns: addOns.map(a => addOnPurchase(a, currency)),
    }),
    coupons: create(CreateQuoteCouponsSchema, {
      coupons: coupons.map(c => create(CreateQuoteCouponSchema, { couponId: c.couponId })),
    }),
    entitlements,
    minimumCommitmentOverride: minimumOverride,
    resourceId,
    usageExamples: (usageExamples ?? [])
      .filter(e => e.quantity.trim() !== '')
      .map(e =>
        create(QuoteUsageExampleSchema, {
          priceComponentId: e.componentId,
          componentName: e.componentId ? undefined : e.name,
          exampleQuantity: e.quantity,
        })
      ),
    ...v2ToCreateQuote(v2, orderedLines),
    schedule: scheduleToProto(schedule),
    ...(extras && extrasToProto(extras, storedExtras)),
  })
}

const wholeNumber = (value: unknown, min: number, max = Number.MAX_SAFE_INTEGER) =>
  typeof value === 'number' && Number.isInteger(value) && value >= min && value <= max
    ? value
    : undefined

/**
 * The form as it stands, before validation, made sendable for the totals preview: a field still
 * being typed (an emptied number) counts as unset, as the server's default would apply.
 */
export const previewFormValues = (values: Partial<QuoteFormValues>): QuoteFormValues => ({
  quote_number: values.quote_number ?? '',
  customer_id: values.customer_id ?? '',
  plan_version_id: values.plan_version_id ?? '',
  start_date: values.start_date,
  billing_start_date: values.billing_start_date,
  end_date: values.end_date,
  trial_duration: wholeNumber(values.trial_duration, 0),
  trial_plan_id: values.trial_plan_id,
  trial_end_action: values.trial_end_action,
  offer: values.offer ?? 'plan',
  offer_id: values.offer_id,
  billing_day_anchor: wholeNumber(values.billing_day_anchor, 1, 31),
  expires_at: values.expires_at,
  valid_until: values.valid_until,
  net_terms: wholeNumber(values.net_terms, 0),
  recipients: (values.recipients ?? []).filter(r => (r?.email ?? '').trim() !== ''),
  activation_condition: values.activation_condition ?? 'ON_START',
  payment_methods_type: values.payment_methods_type ?? 'online',
  card_enabled: values.card_enabled ?? true,
  direct_debit_enabled: values.direct_debit_enabled ?? true,
  bank_account_id: values.bank_account_id,
  auto_advance_invoices: values.auto_advance_invoices ?? true,
  charge_automatically: values.charge_automatically ?? true,
  create_subscription_on_acceptance: values.create_subscription_on_acceptance ?? true,
})
