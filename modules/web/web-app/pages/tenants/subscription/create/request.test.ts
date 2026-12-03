import { describe, expect, it } from 'vitest'

import { buildCreateQuote } from '@/features/quotes/editor/buildCreateQuote'
import { emptyQuoteV2State } from '@/features/quotes/editor/quoteV2'
import { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'
import { ActivationCondition } from '@/rpc/api/subscriptions/v1/models_pb'

import { buildCreateSubscriptionMessage } from './request'

import type { CreateSubscriptionState } from './state'
import type { PriceComponentsState } from '@/features/subscriptions/pricecomponents/PriceComponentsLogic'

const flat = (rate: string) => ({ feeType: 'rate' as const, formData: { term: 'MONTHLY', rate } })

const components: CreateSubscriptionState['components'] = {
  parameterized: [],
  removed: [],
  overridden: [
    { componentId: 'pc_custom', name: 'Platform', productId: 'prod_1', ...flat('450') },
    {
      componentId: 'pc_catalog',
      name: 'Support',
      productId: 'prod_2',
      priceId: 'price_annual',
      ...flat('4990'),
    },
  ],
  extra: [
    { name: 'Onboarding', productId: 'prod_3', priceId: 'price_setup', ...flat('900') },
    { name: 'Training', ...flat('300') },
  ],
}

const state = (over: Partial<CreateSubscriptionState> = {}): CreateSubscriptionState => ({
  customerId: 'c1',
  planVersionId: 'pv1',
  startDate: new Date('2026-12-01T00:00:00Z'),
  billingDay: 'SUB_START_DAY',
  startOfferMode: 'plan',
  trialMode: 'plan',
  activationCondition: ActivationCondition.ON_START,
  paymentMethodsType: 'online',
  autoAdvanceInvoices: true,
  chargeAutomatically: true,
  skipPastInvoices: false,
  components,
  addOns: [],
  coupons: [],
  entitlements: [],
  ...over,
})

describe('a price picked from the catalog', () => {
  it('is sent as the existing price; a custom one as a new price', () => {
    const message = buildCreateSubscriptionMessage(state(), 'USD', undefined)
    const [custom, catalog] = message.components.overriddenComponents
    expect(custom.price.entry.case).toBe('newPrice')
    expect(catalog.price.entry).toEqual(
      expect.objectContaining({ case: 'existingPriceId', value: 'price_annual' })
    )
    const [onboarding, training] = message.components.extraComponents
    expect(onboarding.price.entry).toEqual(
      expect.objectContaining({ case: 'existingPriceId', value: 'price_setup' })
    )
    expect(onboarding.product.ref.case).toBe('existingProductId')
    expect(training.price.entry.case).toBe('newPrice')
  })

  it('is quoted as the existing price too', () => {
    const pricing: PriceComponentsState = { components }
    const quote = buildCreateQuote({
      values: {
        quote_number: '',
        customer_id: 'c1',
        plan_version_id: 'pv1',
        offer: 'plan',
        recipients: [],
        activation_condition: 'ON_START',
        payment_methods_type: 'online',
        auto_advance_invoices: true,
        charge_automatically: true,
        create_subscription_on_acceptance: true,
      },
      currency: 'USD',
      pricing,
      addOns: [],
      coupons: [],
      v2: emptyQuoteV2State(),
      orderedLines: [],
      entitlements: [],
    })
    const [custom, catalog] = quote.components!.overriddenComponents
    expect(custom.price?.entry.case).toBe('newPrice')
    expect(catalog.price?.entry).toEqual(
      expect.objectContaining({ case: 'existingPriceId', value: 'price_annual' })
    )
    expect(quote.components!.extraComponents[0].price?.entry.case).toBe('existingPriceId')
  })
})

describe('an add-on', () => {
  it('keeps its cadence as a parameter, its own price as a price override', () => {
    const message = buildCreateSubscriptionMessage(
      state({
        addOns: [
          { addOnId: 'a_plain', quantity: 2 },
          { addOnId: 'a_annual', parameterization: { billingPeriod: BillingPeriod.ANNUAL } },
          {
            addOnId: 'a_custom',
            priceOverride: { name: 'Priority support', ...flat('250') },
          },
        ],
      }),
      'USD',
      undefined
    )
    const [plain, annual, custom] = message.addOns.addOns as {
      addOnId: string
      quantity: number
      customization?: { case: string; value: unknown }
    }[]
    expect(plain).toEqual({ addOnId: 'a_plain', quantity: 2 })
    expect(annual.customization?.case).toBe('parameterization')
    expect(custom.customization?.case).toBe('priceOverride')
    const override = custom.customization?.value as {
      name: string
      priceEntry: { entry: { case: string; value: { currency: string } } }
    }
    expect(override.name).toBe('Priority support')
    expect(override.priceEntry.entry.case).toBe('newPrice')
    expect(override.priceEntry.entry.value.currency).toBe('USD')
  })
})
