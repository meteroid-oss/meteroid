import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { buildCreateQuote } from '@/features/quotes/editor/buildCreateQuote'
import { emptyQuoteV2State } from '@/features/quotes/editor/quoteV2'
import { AddOnSchema } from '@/rpc/api/addons/v1/models_pb'
import { CreditPackExpiry_Unit, PriceSchema } from '@/rpc/api/prices/v1/models_pb'
import {
  DetailedQuoteSchema,
  QuoteAddOnSchema,
  QuoteComponentSchema,
  QuoteOfferSchema,
  QuoteOfferViewSchema,
  QuoteSchema,
} from '@/rpc/api/quotes/v1/models_pb'
import { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'
import {
  SubscriptionFeeBillingPeriod,
  SubscriptionFeeSchema,
} from '@/rpc/api/subscriptions/v1/models_pb'

import {
  buildQuoteOffer,
  emptyPriceComponentsState,
  quoteOfferToForm,
  quoteToFormSeed,
  quoteToFormValues,
  quoteToPriceComponentsState,
} from './quoteFormSeed'

import type { QuoteFormSeed } from './quoteFormSeed'
import type { PaymentMethodsConfigSchema } from '@/rpc/api/subscriptions/v1/models_pb'
import type { MessageInitShape } from '@bufbuild/protobuf'

const rate = (value: string) =>
  create(SubscriptionFeeSchema, { fee: { case: 'rate', value: { rate: value } } })

describe('quoteToPriceComponentsState', () => {
  it('seeds a discounted line with its list price, not the net one', () => {
    const quote = create(DetailedQuoteSchema, {
      components: [
        create(QuoteComponentSchema, {
          name: 'Onboarding',
          period: SubscriptionFeeBillingPeriod.ONE_TIME,
          fee: rate('80'),
          listFee: rate('100'),
          discountPercent: '20',
        }),
      ],
    })
    const seeded = JSON.stringify(quoteToPriceComponentsState(quote, []).components.extra)
    expect(seeded).toContain('"100"')
    expect(seeded).not.toContain('"80"')
  })
})

describe('the resource a quote is for', () => {
  const quote = create(DetailedQuoteSchema, {
    quote: create(QuoteSchema, { customerId: 'c1', resourceId: 'r1' }),
  })

  it('is kept when the quote is edited', () => {
    expect(quoteToFormSeed(quote, []).resourceId).toBe('r1')
  })
})

describe('an edited quote', () => {
  it('starts on its one start date, and expires on its expiry or the deprecated one', () => {
    const values = quoteToFormValues(
      create(DetailedQuoteSchema, {
        quote: create(QuoteSchema, { billingStartDate: '2027-01-15', validUntil: '2026-12-31' }),
      })
    )
    expect(values.start_date?.getDate()).toBe(15)
    expect(values.expires_at?.getMonth()).toBe(11)
    expect(values).not.toHaveProperty('valid_until')
  })

  it('carries its saved schedule, sent back as it is', () => {
    const seed = quoteToFormSeed(
      create(DetailedQuoteSchema, {
        schedule: { phases: [{ offsetMonths: 12, label: 'Year 2' }], term: { termMonths: 24 } },
      }),
      []
    )
    expect(seed.schedule?.phases.map(p => p.label)).toEqual(['Year 2'])
    expect(seed.schedule?.term?.termMonths).toBe(24)
  })
})

describe('the offer a quote gives', () => {
  const offer = (asked: MessageInitShape<typeof QuoteOfferSchema>['asked']) =>
    create(QuoteOfferViewSchema, { asked: create(QuoteOfferSchema, { asked }) })

  it('reads a quote saved without an offer as giving none', () => {
    expect(quoteOfferToForm(undefined)).toEqual({ offer: 'none', offer_id: undefined })
  })

  it('reads the plan’s and a catalog offer', () => {
    expect(quoteOfferToForm(offer({ case: 'plan', value: true }))).toEqual({
      offer: 'plan',
      offer_id: undefined,
    })
    expect(quoteOfferToForm(offer({ case: 'offerId', value: 'o1' }))).toEqual({
      offer: 'catalog',
      offer_id: 'o1',
    })
  })

  it('sends back what it read', () => {
    expect(buildQuoteOffer('none', undefined)).toBeUndefined()
    expect(buildQuoteOffer('plan')?.asked).toEqual({ case: 'plan', value: true })
    expect(buildQuoteOffer('catalog', 'o1')?.asked).toEqual({ case: 'offerId', value: 'o1' })
    expect(buildQuoteOffer('catalog', undefined)).toBeUndefined()
  })
})

describe('an add-on read back from a quote', () => {
  const price = (id: string, rate: string, cadence = BillingPeriod.MONTHLY, archivedAt?: string) =>
    create(PriceSchema, {
      id,
      currency: 'EUR',
      cadence,
      archivedAt,
      pricing: { case: 'ratePricing', value: { rate } },
    })
  const support = create(AddOnSchema, {
    id: 'ao1',
    name: 'Support',
    productId: 'prod_support',
    prices: [
      price('monthly', '50'),
      price('yearly', '500', BillingPeriod.ANNUAL),
      price('old', '40', BillingPeriod.MONTHLY, '2026-01-01T00:00:00Z'),
    ],
  })

  const seedOf = (
    line: MessageInitShape<typeof QuoteAddOnSchema>,
    ownPrices: ReturnType<typeof price>[] = []
  ) =>
    quoteToFormSeed(
      create(DetailedQuoteSchema, {
        quote: create(QuoteSchema, { currency: 'EUR' }),
        components: [
          create(QuoteComponentSchema, {
            priceComponentId: 'pc1',
            name: 'Platform',
            period: SubscriptionFeeBillingPeriod.MONTHLY,
            fee: rate('100'),
          }),
        ],
        addOns: [
          create(QuoteAddOnSchema, {
            addOnId: 'ao1',
            name: 'Support',
            quantity: 2,
            period: SubscriptionFeeBillingPeriod.MONTHLY,
            ...line,
          }),
        ],
      }),
      [],
      [],
      [support],
      ownPrices
    )

  // Saving the edited quote sends the add-on back as the editor holds it.
  const sentAgain = (seed: QuoteFormSeed) =>
    buildCreateQuote({
      values: {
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
      currency: 'EUR',
      pricing: emptyPriceComponentsState(),
      addOns: seed.addOns,
      coupons: [],
      v2: emptyQuoteV2State(),
      orderedLines: [],
      entitlements: [],
    }).addOns?.addOns[0]

  it('on its catalog price on the plan cadence is sent without a price of its own', () => {
    const seed = seedOf({ priceId: 'monthly', fee: rate('50') })
    expect(seed.addOns).toEqual([{ addOnId: 'ao1', quantity: 2 }])
    const sent = sentAgain(seed)
    expect(sent?.quantity).toBe(2)
    expect(sent?.customization.case).toBeUndefined()
  })

  it('on its catalog price with a line discount is still the catalog price', () => {
    const seed = seedOf({
      priceId: 'monthly',
      fee: rate('40'),
      listFee: rate('50'),
      discountPercent: '20',
    })
    expect(seed.addOns).toEqual([{ addOnId: 'ao1', quantity: 2 }])
  })

  it('on another of its catalog prices keeps that cadence', () => {
    const seed = seedOf({
      priceId: 'yearly',
      fee: rate('500'),
      period: SubscriptionFeeBillingPeriod.YEARLY,
    })
    expect(seed.addOns[0].parameterization).toEqual({ billingPeriod: BillingPeriod.ANNUAL })
    const sent = sentAgain(seed)
    expect(sent?.customization.case).toBe('parameterization')
    expect(
      sent?.customization.case === 'parameterization' && sent.customization.value.billingPeriod
    ).toBe(BillingPeriod.ANNUAL)
  })

  it('at a price of its own equal to a catalog one stays its own', () => {
    const own = price('own', '50')
    const seed = seedOf({ priceId: 'own', customPrice: true, name: 'Support+', fee: rate('50') }, [
      own,
    ])
    expect(seed.addOns[0].priceOverride?.name).toBe('Support+')
    const sent = sentAgain(seed)
    expect(sent?.customization.case).toBe('priceOverride')
    if (sent?.customization.case !== 'priceOverride') return
    expect(sent.customization.value.name).toBe('Support+')
    const entry = sent.customization.value.priceEntry?.entry
    expect(entry?.case).toBe('newPrice')
    if (entry?.case !== 'newPrice') return
    expect(entry.value.currency).toBe('EUR')
    expect(entry.value.cadence).toBe(BillingPeriod.MONTHLY)
    expect(entry.value.pricing.case === 'ratePricing' && entry.value.pricing.value.rate).toBe('50')
  })

  it('at a credit pack price of its own keeps the pack as it was made', () => {
    const own = create(PriceSchema, {
      id: 'own_pack',
      currency: 'EUR',
      cadence: BillingPeriod.MONTHLY,
      pricing: {
        case: 'creditPricing',
        value: {
          unitPrice: '90',
          quantity: 1,
          creditAmount: '100',
          expiry: { unit: CreditPackExpiry_Unit.MONTH, value: 3 },
        },
      },
    })
    const credit = create(SubscriptionFeeSchema, {
      fee: {
        case: 'credit',
        value: { rate: '90', quantity: 1, total: '90', creditAmount: '100', creditTotal: '100' },
      },
    })
    const seed = seedOf({ priceId: 'own_pack', customPrice: true, fee: credit }, [own])
    expect(seed.addOns[0].priceOverride?.feeType).toBe('credit')
    const sent = sentAgain(seed)
    const entry =
      sent?.customization.case === 'priceOverride'
        ? sent.customization.value.priceEntry?.entry
        : undefined
    expect(entry?.case).toBe('newPrice')
    if (entry?.case !== 'newPrice' || entry.value.pricing.case !== 'creditPricing') return
    expect(entry.value.pricing.value.unitPrice).toBe('90')
    expect(entry.value.pricing.value.creditAmount).toBe('100')
    expect(entry.value.pricing.value.expiry?.value).toBe(3)
  })

  it('at a credit pack price of its own no longer listed is rebuilt from its fee', () => {
    const credit = create(SubscriptionFeeSchema, {
      fee: {
        case: 'credit',
        value: { rate: '90', quantity: 1, total: '90', creditAmount: '100', creditTotal: '100' },
      },
    })
    const seed = seedOf({ priceId: 'gone', customPrice: true, fee: credit })
    expect(seed.addOns[0].priceOverride?.feeType).toBe('credit')
  })

  it('on a price since archived keeps the quoted amount as its own', () => {
    const seed = seedOf({ priceId: 'old', fee: rate('40') })
    expect(seed.addOns[0].priceOverride?.name).toBe('Support')
  })

  it('charging per seat keeps its seats, at the catalog price and at its own', () => {
    const seats = (initialSlots: number) =>
      create(SubscriptionFeeSchema, {
        fee: { case: 'slot', value: { unit: 'seat', unitRate: '10', initialSlots } },
      })
    const catalog = seedOf({ priceId: 'monthly', fee: seats(4) })
    expect(catalog.addOns[0].parameterization).toEqual({ initialSlotCount: 4 })
    const sentCatalog = sentAgain(catalog)
    expect(
      sentCatalog?.customization.case === 'parameterization' &&
        sentCatalog.customization.value.initialSlotCount
    ).toBe(4)

    const own = seedOf({ priceId: 'own', customPrice: true, fee: seats(7) })
    expect(own.addOns[0].priceOverride?.feeType).toBe('slot')
    const sent = sentAgain(own)
    expect(
      sent?.customization.case === 'priceOverride' &&
        sent.customization.value.parameters?.initialSlotCount
    ).toBe(7)
  })

  it('of an add-on no longer offered is sent as it was', () => {
    const seed = quoteToFormSeed(
      create(DetailedQuoteSchema, {
        quote: create(QuoteSchema, { currency: 'EUR' }),
        addOns: [create(QuoteAddOnSchema, { addOnId: 'gone', quantity: 1, fee: rate('9') })],
      }),
      []
    )
    expect(seed.addOns).toEqual([{ addOnId: 'gone', quantity: 1 }])
  })
})

describe('the payment schedule and volume agreement read back from a quote', () => {
  it('are the stored ones', () => {
    const seed = quoteToFormSeed(
      create(DetailedQuoteSchema, {
        milestones: [
          { label: 'Signature', amountSubunit: 50_000n, due: 'SIGNATURE' },
          { label: 'Go-live', amountSubunit: 25_000n, due: 'DATE', dueDate: '2027-03-01' },
          { label: 'Launch', amountSubunit: 25_000n, due: 'EVENT' },
        ],
        volumeAgreement: { id: 'va1', name: 'Group' },
      }),
      []
    )
    expect(seed.extras?.agreementId).toBe('va1')
    expect(seed.extras?.milestones.map(m => [m.label, m.amountSubunit, m.due.case])).toEqual([
      ['Signature', 50_000n, 'onSignature'],
      ['Go-live', 25_000n, 'onDate'],
      ['Launch', 25_000n, 'onEvent'],
    ])
    expect(seed.extras?.milestones[1].due.value).toBe('2027-03-01')
  })
})

describe('the payment methods read back from a quote', () => {
  const resent = (paymentMethodsConfig: MessageInitShape<typeof PaymentMethodsConfigSchema>) => {
    const values = quoteToFormValues(
      create(DetailedQuoteSchema, { quote: create(QuoteSchema, { paymentMethodsConfig }) })
    )
    return buildCreateQuote({
      values: {
        customer_id: 'c1',
        plan_version_id: 'pv1',
        offer: 'plan',
        recipients: [],
        activation_condition: 'ON_START',
        payment_methods_type: values.payment_methods_type ?? 'online',
        card_enabled: values.card_enabled ?? true,
        direct_debit_enabled: values.direct_debit_enabled ?? true,
        bank_account_id: values.bank_account_id,
        auto_advance_invoices: true,
        charge_automatically: false,
        create_subscription_on_acceptance: true,
      },
      currency: 'EUR',
      pricing: emptyPriceComponentsState(),
      addOns: [],
      coupons: [],
      v2: emptyQuoteV2State(),
      orderedLines: [],
      entitlements: [],
    }).paymentMethodsConfig
  }

  it('keep the bank account paid to', () => {
    const config = resent({
      config: { case: 'bankTransfer', value: { bankAccountId: 'ba_1' } },
    })
    expect(config?.config.case).toBe('bankTransfer')
    expect(config?.config.case === 'bankTransfer' && config.config.value.bankAccountId).toBe(
      'ba_1'
    )
  })

  it('keep a method turned off online', () => {
    const config = resent({
      config: {
        case: 'online',
        value: { config: { card: { enabled: true }, directDebit: { enabled: false } } },
      },
    })
    expect(config?.config.case).toBe('online')
    if (config?.config.case !== 'online') return
    expect(config.config.value.config?.card?.enabled).toBe(true)
    expect(config.config.value.config?.directDebit?.enabled).toBe(false)
  })

  it('stay the invoicing entity’s when nothing was turned off', () => {
    const config = resent({ config: { case: 'online', value: {} } })
    expect(config?.config.case === 'online' && config.config.value.config).toBeUndefined()
    expect(resent({ config: { case: 'external', value: {} } })?.config.case).toBe('external')
  })
})
