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
  startsToday: false,
  startOfferMode: 'plan',
  trialMode: 'plan',
  activationCondition: ActivationCondition.ON_START,
  paymentMethodsType: 'online',
  cardEnabled: true,
  directDebitEnabled: true,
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
        card_enabled: true,
        direct_debit_enabled: true,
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
    const [plain, annual, custom] = message.addOns.addOns
    expect(plain.addOnId).toBe('a_plain')
    expect(plain.quantity).toBe(2)
    expect(plain.customization.case).toBeUndefined()
    expect(annual.customization.case).toBe('parameterization')
    expect(custom.customization.case).toBe('priceOverride')
    if (custom.customization.case !== 'priceOverride') return
    const override = custom.customization.value
    expect(override.name).toBe('Priority support')
    const entry = override.priceEntry?.entry
    expect(entry?.case).toBe('newPrice')
    expect(entry?.case === 'newPrice' && entry.value.currency).toBe('USD')
  })

  it('charging per seat keeps its seats at its own price and at the catalog one', () => {
    const message = buildCreateSubscriptionMessage(
      state({
        addOns: [
          {
            addOnId: 'a_seats_custom',
            parameterization: { initialSlotCount: 5 },
            priceOverride: { name: 'Seats', ...flat('20') },
          },
          { addOnId: 'a_seats', parameterization: { initialSlotCount: 3 } },
        ],
      }),
      'USD',
      undefined
    )
    const [custom, catalog] = message.addOns.addOns
    expect(
      custom.customization.case === 'priceOverride' &&
        custom.customization.value.parameters?.initialSlotCount
    ).toBe(5)
    expect(
      catalog.customization.case === 'parameterization' &&
        catalog.customization.value.initialSlotCount
    ).toBe(3)
  })
})

describe('the start date', () => {
  it('is left to the server when it is today, the browser being maybe on another day than UTC', () => {
    expect(
      buildCreateSubscriptionMessage(state({ startsToday: true }), 'USD', undefined).startDate
    ).toBeUndefined()
    expect(buildCreateSubscriptionMessage(state(), 'USD', undefined).startDate).toBe('2026-12-01')
  })
})

describe('the billing day', () => {
  it('is the anniversary when unset, else the day of the month picked', () => {
    expect(buildCreateSubscriptionMessage(state(), 'USD', undefined).billingDayAnchor).toBeUndefined()
    expect(
      buildCreateSubscriptionMessage(state({ billingDayAnchor: 1 }), 'USD', undefined)
        .billingDayAnchor
    ).toBe(1)
    expect(
      buildCreateSubscriptionMessage(state({ billingDayAnchor: 15 }), 'USD', undefined)
        .billingDayAnchor
    ).toBe(15)
  })
})

describe('the start offer and trial', () => {
  it('asks nothing for the plan’s: the server gives them unless the customer already had them', () => {
    const message = buildCreateSubscriptionMessage(state(), 'USD', undefined)
    expect(message.offer).toBeUndefined()
    expect(message.trial).toBeUndefined()
  })

  it('asks none and a catalog offer explicitly', () => {
    expect(
      buildCreateSubscriptionMessage(state({ startOfferMode: 'none' }), 'USD', undefined).offer
    ).toEqual({ offer: { case: 'none', value: true } })
    expect(
      buildCreateSubscriptionMessage(
        state({ startOfferMode: 'catalog', startOfferId: 'ofr_1' }),
        'USD',
        undefined
      ).offer
    ).toEqual({ offer: { case: 'offerId', value: 'ofr_1' } })
  })
})

describe('the payment methods', () => {
  const methods = (over: Partial<CreateSubscriptionState>) =>
    buildCreateSubscriptionMessage(state(over), 'USD', undefined).paymentMethodsConfig.config

  it('inherit the invoicing entity’s online methods while both are on', () => {
    const config = methods({})
    expect(config.case).toBe('online')
    expect(config.case === 'online' && config.value.config).toBeUndefined()
  })

  it('name each online method once one is turned off', () => {
    const config = methods({ directDebitEnabled: false })
    expect(config.case === 'online' && config.value.config).toEqual(
      expect.objectContaining({
        card: expect.objectContaining({ enabled: true }),
        directDebit: expect.objectContaining({ enabled: false }),
      })
    )
  })

  it('carry the bank account picked for a bank transfer, none for the entity’s', () => {
    const picked = methods({ paymentMethodsType: 'bankTransfer', bankAccountId: 'ba_1' })
    expect(picked.case === 'bankTransfer' && picked.value.bankAccountId).toBe('ba_1')
    const entity = methods({ paymentMethodsType: 'bankTransfer' })
    expect(entity.case === 'bankTransfer' && entity.value.bankAccountId).toBeUndefined()
    expect(methods({ paymentMethodsType: 'external' }).case).toBe('external')
  })
})
