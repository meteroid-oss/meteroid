import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { addOnPurchase } from '@/features/pricing/lines/addOnPurchase'
import { buildCreateQuote } from '@/features/quotes/editor/buildCreateQuote'
import {
  decodeExtras,
  emptyExtras,
  encodeExtras,
  extrasToProto,
} from '@/features/quotes/editor/quoteExtras'
import {
  NO_RECIPIENT,
  createQuoteSchema,
  filledRecipients,
  prefilledRecipients,
  sendRecipientsIssue,
} from '@/features/quotes/editor/quoteFormSchema'
import { billingDayLabel } from '@/features/quotes/editor/quoteLabels'
import { newTerm } from '@/features/quotes/editor/quoteSchedule'
import { emptyQuoteV2State } from '@/features/quotes/editor/quoteV2'
import { emptyPriceComponentsState } from '@/features/quotes/quoteFormSeed'
import { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'
import { MilestoneSchema } from '@/rpc/api/subscriptionphases/v1/subscriptionphases_pb'

import type { AddOnSelection } from '@/features/pricing/lines/addOnPrice'
import type { QuoteExtras } from '@/features/quotes/editor/quoteExtras'
import type { QuoteFormValues } from '@/features/quotes/editor/quoteFormSchema'
import type { QuoteScheduleState } from '@/features/quotes/editor/quoteSchedule'

const values = (over: Partial<QuoteFormValues> = {}): QuoteFormValues => ({
  quote_number: '',
  customer_id: 'c1',
  plan_version_id: 'pv1',
  offer: 'plan',
  recipients: [{ name: 'Ada', email: 'ada@example.com' }],
  activation_condition: 'ON_START',
  payment_methods_type: 'online',
  card_enabled: true,
  direct_debit_enabled: true,
  auto_advance_invoices: true,
  charge_automatically: true,
  create_subscription_on_acceptance: true,
  ...over,
})

const request = (
  data: QuoteFormValues,
  addOns: AddOnSelection[] = [],
  schedule?: QuoteScheduleState,
  extras?: QuoteExtras,
  storedExtras?: QuoteExtras
) =>
  buildCreateQuote({
    values: data,
    currency: 'EUR',
    pricing: emptyPriceComponentsState(),
    addOns,
    coupons: [],
    v2: emptyQuoteV2State(),
    orderedLines: [],
    entitlements: [],
    schedule,
    extras,
    storedExtras,
  })

describe('an add-on on a quote', () => {
  it('at its catalog price is sent without a price of its own', () => {
    const sent = addOnPurchase({ addOnId: 'ao1' }, 'EUR')
    expect(sent.addOnId).toBe('ao1')
    expect(sent.quantity).toBe(1)
    expect(sent.customization.case).toBeUndefined()
  })

  it('on another of its prices is sent with that cadence', () => {
    const sent = addOnPurchase(
      { addOnId: 'ao1', quantity: 3, parameterization: { billingPeriod: BillingPeriod.ANNUAL } },
      'EUR'
    )
    expect(sent.quantity).toBe(3)
    expect(sent.customization.case).toBe('parameterization')
    expect(
      sent.customization.case === 'parameterization' && sent.customization.value.billingPeriod
    ).toBe(BillingPeriod.ANNUAL)
  })

  it('repriced is sent with its own price and name', () => {
    const [sent] =
      request(values(), [
        {
          addOnId: 'ao1',
          quantity: 2,
          priceOverride: {
            name: 'Premium support',
            feeType: 'rate',
            formData: { term: 'MONTHLY', rate: '45' },
          },
        },
      ]).addOns?.addOns ?? []
    expect(sent?.quantity).toBe(2)
    expect(sent?.customization.case).toBe('priceOverride')
    if (sent?.customization.case !== 'priceOverride') return
    expect(sent.customization.value.name).toBe('Premium support')
    const entry = sent.customization.value.priceEntry?.entry
    expect(entry?.case).toBe('newPrice')
    if (entry?.case !== 'newPrice') return
    expect(entry.value.currency).toBe('EUR')
    expect(entry.value.cadence).toBe(BillingPeriod.MONTHLY)
    expect(entry.value.pricing.case === 'ratePricing' && entry.value.pricing.value.rate).toBe('45')
  })
})

describe('a seat add-on', () => {
  it('sends its seats at the catalog price and at its own', () => {
    const catalog = addOnPurchase(
      { addOnId: 'ao1', parameterization: { initialSlotCount: 4 } },
      'EUR'
    )
    expect(
      catalog.customization.case === 'parameterization' &&
        catalog.customization.value.initialSlotCount
    ).toBe(4)
    const own = addOnPurchase(
      {
        addOnId: 'ao1',
        parameterization: { initialSlotCount: 6 },
        priceOverride: { name: 'Seats', feeType: 'rate', formData: { term: 'MONTHLY', rate: '9' } },
      },
      'EUR'
    )
    expect(
      own.customization.case === 'priceOverride' &&
        own.customization.value.parameters?.initialSlotCount
    ).toBe(6)
  })

  it('without seats sends no parameters with its own price', () => {
    const own = addOnPurchase(
      {
        addOnId: 'ao1',
        priceOverride: {
          name: 'Support',
          feeType: 'rate',
          formData: { term: 'MONTHLY', rate: '9' },
        },
      },
      'EUR'
    )
    expect(
      own.customization.case === 'priceOverride' ? own.customization.value.parameters : 'none'
    ).toBeUndefined()
  })
})

describe('the payment schedule and volume agreement', () => {
  const milestone = (label: string, amount: bigint) =>
    create(MilestoneSchema, {
      label,
      amountSubunit: amount,
      due: { case: 'onSignature', value: {} },
    })
  const stored: QuoteExtras = { milestones: [milestone('Signature', 5000n)], agreementId: 'va1' }

  it('are sent with a new quote, none included', () => {
    const none = request(values(), [], undefined, emptyExtras())
    expect(none.paymentSchedule?.milestones).toEqual([])
    expect(none.volumeAgreement).toBeDefined()
    expect(none.volumeAgreement?.agreementId).toBeUndefined()

    const sent = request(values(), [], undefined, stored)
    expect(sent.paymentSchedule?.milestones.map(m => [m.label, m.amountSubunit])).toEqual([
      ['Signature', 5000n],
    ])
    expect(sent.volumeAgreement?.agreementId).toBe('va1')
  })

  it('are left out of an update that keeps them, so the stored ones stay', () => {
    const kept = request(values(), [], undefined, { ...stored }, stored)
    expect(kept.paymentSchedule).toBeUndefined()
    expect(kept.volumeAgreement).toBeUndefined()
  })

  it('are cleared by an update that removes them', () => {
    const cleared = request(values(), [], undefined, emptyExtras(), stored)
    expect(cleared.paymentSchedule).toBeDefined()
    expect(cleared.paymentSchedule?.milestones).toEqual([])
    expect(cleared.volumeAgreement).toBeDefined()
    expect(cleared.volumeAgreement?.agreementId).toBeUndefined()
  })

  it('are sent on an update when changed, each on its own', () => {
    const changed = extrasToProto(
      { milestones: [milestone('Signature', 6000n)], agreementId: 'va1' },
      stored
    )
    expect(changed.paymentSchedule?.milestones[0]?.amountSubunit).toBe(6000n)
    expect(changed.volumeAgreement).toBeUndefined()
    const moved = extrasToProto({ ...stored, agreementId: 'va2' }, stored)
    expect(moved.paymentSchedule).toBeUndefined()
    expect(moved.volumeAgreement?.agreementId).toBe('va2')
  })

  it('survive an autosaved draft unchanged', () => {
    const back = decodeExtras(JSON.parse(JSON.stringify(encodeExtras(stored))))
    expect(back).toBeDefined()
    const sent = extrasToProto(back!, stored)
    expect(sent.paymentSchedule).toBeUndefined()
    expect(sent.volumeAgreement).toBeUndefined()
  })

  it('are not sent by a template, which has none', () => {
    const sent = request(values())
    expect(sent.paymentSchedule).toBeUndefined()
    expect(sent.volumeAgreement).toBeUndefined()
  })
})

describe('the recipients', () => {
  const parse = (recipients: QuoteFormValues['recipients']) =>
    createQuoteSchema.safeParse({ customer_id: 'c1', plan_version_id: 'pv1', recipients })

  it('may be none on a draft, an empty row counting as none', () => {
    expect(parse([]).success).toBe(true)
    expect(parse([{ name: '', email: '' }]).success).toBe(true)
    expect(request(values({ recipients: [{ name: ' ', email: '' }] })).recipients).toEqual([])
  })

  it('are sent trimmed, the empty rows left out', () => {
    const sent = request(
      values({
        recipients: [
          { name: ' Ada ', email: 'ada@example.com ' },
          { name: '', email: '' },
        ],
      })
    ).recipients
    expect(sent.map(r => [r.name, r.email])).toEqual([['Ada', 'ada@example.com']])
  })

  it('refuse a row half filled in', () => {
    const named = parse([{ name: 'Ada', email: '' }])
    expect(named.success).toBe(false)
    expect(named.error?.issues[0]?.path).toEqual(['recipients', 0, 'email'])
    const emailed = parse([{ name: '', email: 'ada@example.com' }])
    expect(emailed.error?.issues[0]?.path).toEqual(['recipients', 0, 'name'])
  })

  it('are needed to send the quote', () => {
    expect(sendRecipientsIssue([])).toBe(NO_RECIPIENT)
    expect(sendRecipientsIssue(undefined)).toBe(NO_RECIPIENT)
    expect(sendRecipientsIssue([{ name: '', email: '' }])).toBe(NO_RECIPIENT)
    expect(sendRecipientsIssue([{ name: 'Ada', email: 'ada@example.com' }])).toBeUndefined()
    expect(filledRecipients([{ name: 'Ada', email: 'ada@example.com' }])).toHaveLength(1)
  })
})

describe('the billing day', () => {
  const valid = (day: number) =>
    createQuoteSchema.safeParse({
      customer_id: 'c1',
      plan_version_id: 'pv1',
      recipients: [],
      billing_day_anchor: day,
    }).success

  it('is any day of the month', () => {
    expect(valid(15)).toBe(true)
    expect(valid(31)).toBe(true)
    expect(valid(32)).toBe(false)
    expect(valid(0)).toBe(false)
    expect(request(values({ billing_day_anchor: 15 })).billingDayAnchor).toBe(15)
  })

  it('is the start day with a term, whatever day was chosen', () => {
    const sent = request(values({ billing_day_anchor: 15 }), [], { phases: [], term: newTerm() })
    expect(sent.billingDayAnchor).toBeUndefined()
  })

  it('reads as the anniversary, the 1st or its day', () => {
    expect(billingDayLabel()).toBe('Anniversary of the start date')
    expect(billingDayLabel(1)).toBe('1st of the month')
    expect(billingDayLabel(15)).toBe('Day 15')
  })
})

describe("the customer's billing contact as recipient", () => {
  const customer = { id: 'c1', name: 'Acme', billingEmail: 'billing@acme.test' }
  const blank = [{ name: '', email: '' }]

  it('fills the blank row of a new quote', () => {
    expect(prefilledRecipients(blank, customer)).toEqual([
      { name: 'Acme', email: 'billing@acme.test' },
    ])
  })

  it('fills it when another customer is picked than the one saved', () => {
    expect(prefilledRecipients(blank, customer, 'c0')).toHaveLength(1)
  })

  it('leaves a reopened quote or draft saved without recipients as it was', () => {
    expect(prefilledRecipients(blank, customer, 'c1')).toBeUndefined()
  })

  it('never replaces a recipient typed in, nor fills without a billing email', () => {
    const typed = [{ name: 'Ada', email: 'ada@acme.test' }]
    expect(prefilledRecipients(typed, customer)).toBeUndefined()
    expect(prefilledRecipients(blank, { id: 'c1', name: 'Acme' })).toBeUndefined()
  })
})
