import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { buildCreateQuote } from '@/features/quotes/editor/buildCreateQuote'
import {
  decodeSnapshot,
  encodeSnapshot,
  toTemplatePayload,
} from '@/features/quotes/editor/draftPayload'
import {
  decodeSchedule,
  emptySchedule,
  encodeSchedule,
  hasRamp,
  introDiscountError,
  introDiscountOf,
  newTerm,
  withLength,
  scheduleRules,
  termIssues,
  termWords,
  wholeMonthsBetween,
  withIntroDiscount,
} from '@/features/quotes/editor/quoteSchedule'
import { emptyQuoteV2State } from '@/features/quotes/editor/quoteV2'
import { emptyPriceComponentsState } from '@/features/quotes/quoteFormSeed'
import {
  PhaseMinimum_Mode,
  PlanPhaseTemplateSchema,
  QuoteTermSchema,
} from '@/rpc/api/subscriptionphases/v1/subscriptionphases_pb'

import type { QuoteFormValues } from '@/features/quotes/editor/quoteFormSchema'
import type { QuoteScheduleState } from '@/features/quotes/editor/quoteSchedule'

const phase = (offsetMonths: number, label?: string, price?: string) =>
  create(PlanPhaseTemplateSchema, {
    offsetMonths,
    label,
    terms: { components: price ? [{ lineageId: 'fee', price }] : [] },
  })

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

const request = (data: QuoteFormValues, schedule?: QuoteScheduleState) =>
  buildCreateQuote({
    values: data,
    currency: 'EUR',
    pricing: emptyPriceComponentsState(),
    addOns: [],
    coupons: [],
    v2: emptyQuoteV2State(),
    orderedLines: [],
    entitlements: [],
    schedule,
  })

describe('the intro discount', () => {
  it('is a promotion of a first phase, made for it when there is none', () => {
    const phases = withIntroDiscount([phase(12, 'Year 2', '1200')], { percent: '20', months: 3 })
    expect(phases.map(p => p.offsetMonths)).toEqual([0, 12])
    expect(phases[0].terms?.promotions[0]?.months).toBe(3)
    expect(introDiscountOf(phases)).toEqual({ percent: '20', months: 3 })
    expect(hasRamp([phases[0]])).toBe(false)
    expect(hasRamp(phases)).toBe(true)
  })

  it('replaces the one the first phase had and keeps its other terms', () => {
    const first = withIntroDiscount([phase(0, 'Pilot', '600')], { percent: '20', months: 3 })
    const next = withIntroDiscount(first, { percent: '10', months: 6 })
    expect(next).toHaveLength(1)
    expect(next[0].label).toBe('Pilot')
    expect(next[0].terms?.components[0]?.price).toBe('600')
    expect(next[0].terms?.promotions).toHaveLength(1)
    expect(introDiscountOf(next)).toEqual({ percent: '10', months: 6 })
  })

  it('takes away the first phase made only to carry it', () => {
    const phases = withIntroDiscount([phase(12, 'Year 2', '1200')], { percent: '20', months: 3 })
    expect(withIntroDiscount(phases, undefined).map(p => p.offsetMonths)).toEqual([12])
    const pilot = withIntroDiscount([phase(0, 'Pilot')], { percent: '20', months: 3 })
    expect(withIntroDiscount(pilot, undefined).map(p => p.label)).toEqual(['Pilot'])
  })

  it('is refused out of range', () => {
    expect(introDiscountError({ percent: '0', months: 3 })).toBeDefined()
    expect(introDiscountError({ percent: '120', months: 3 })).toBeDefined()
    expect(introDiscountError({ percent: '15', months: 0 })).toBeDefined()
    expect(introDiscountError({ percent: '15', months: 3 })).toBeUndefined()
  })
})

describe('the schedule against the subscription terms', () => {
  it('rules out an end date with a term, and a billing day with a term or a ramp', () => {
    expect(scheduleRules(emptySchedule())).toEqual({
      endsWithTerm: false,
      renewsOnStartDay: false,
    })
    expect(scheduleRules({ phases: [phase(0, 'Pilot')] }).renewsOnStartDay).toBe(false)
    expect(scheduleRules({ phases: [phase(12)] }).renewsOnStartDay).toBe(true)
    expect(scheduleRules({ phases: [], term: newTerm() })).toEqual({
      endsWithTerm: true,
      renewsOnStartDay: true,
    })
  })

  it('sends the schedule, without the end date and billing day it conflicts with', () => {
    const data = values({
      start_date: new Date(2027, 0, 15),
      end_date: new Date(2028, 0, 15),
      billing_day_anchor: 1,
    })
    const plain = request(data, emptySchedule())
    expect(plain.endDate).toBe('2028-01-15')
    expect(plain.billingDayAnchor).toBe(1)
    expect(plain.schedule?.phases).toEqual([])

    const withTerm = request(data, { phases: [phase(12, 'Year 2', '1300')], term: newTerm(24) })
    expect(withTerm.endDate).toBeUndefined()
    expect(withTerm.billingDayAnchor).toBeUndefined()
    expect(withTerm.schedule?.term?.termMonths).toBe(24)
    expect(withTerm.schedule?.phases.map(p => p.offsetMonths)).toEqual([12])
  })

  it('keeps the stored schedule when the editor has none, and starts on one date', () => {
    const sent = request(values({ billing_start_date: new Date(2027, 2, 1) }))
    expect(sent.schedule).toBeUndefined()
    expect(sent.startDate).toBe('2027-03-01')
    expect(sent.billingStartDate).toBe('2027-03-01')
  })

  it('leaves the number to the server when none is typed', () => {
    expect(request(values()).quoteNumber).toBeUndefined()
    expect(request(values({ quote_number: ' Q-7 ' })).quoteNumber).toBe('Q-7')
  })

  it('suggests a term from whole months between the start and the end', () => {
    expect(wholeMonthsBetween(new Date(2027, 0, 15), new Date(2028, 0, 15))).toBe(12)
    expect(wholeMonthsBetween(new Date(2027, 0, 15), new Date(2028, 0, 14))).toBeUndefined()
    expect(wholeMonthsBetween(undefined, new Date(2028, 0, 15))).toBeUndefined()
  })
})

describe('the contract term', () => {
  it('reads in deal words', () => {
    expect(termWords(newTerm())).toBe("1 year · renews for 1 year · 30 days' notice")
    expect(
      termWords(create(QuoteTermSchema, { termMonths: 18, autoRenew: false, renewalMonths: 18 }))
    ).toBe('18 months · ends with the term')
  })

  it('is refused as the server refuses it', () => {
    expect(termIssues(newTerm())).toEqual([])
    expect(termIssues(create(QuoteTermSchema, { ...newTerm(), termMonths: 0 }))).toHaveLength(2)
    expect(termIssues(create(QuoteTermSchema, { ...newTerm(1), noticeDays: 30 }))).toEqual([
      'The notice is at most 27 days for a 1 month commitment',
    ])
  })

  it('cuts its notice to fit a short commitment', () => {
    expect(newTerm(1).noticeDays).toBe(27)
    expect(withLength(newTerm(), 1).noticeDays).toBe(27)
    expect(withLength(newTerm(), 24).noticeDays).toBe(30)
  })
})

describe('the schedule in a draft', () => {
  const schedule: QuoteScheduleState = {
    phases: [
      create(PlanPhaseTemplateSchema, {
        offsetMonths: 12,
        label: 'Year 2',
        terms: {
          components: [{ lineageId: 'fee', price: '1300' }],
          minimum: { mode: PhaseMinimum_Mode.AMOUNT, amountSubunit: 150000n },
        },
      }),
    ],
    term: newTerm(24),
  }

  it('comes back as it was saved', () => {
    const decoded = decodeSchedule(JSON.parse(JSON.stringify(encodeSchedule(schedule))))
    expect(decoded?.phases[0]?.terms?.minimum?.amountSubunit).toBe(150000n)
    expect(decoded?.term?.termMonths).toBe(24)

    const snapshot = decodeSnapshot(
      encodeSnapshot({
        values: {},
        priceComponents: emptyPriceComponentsState(),
        addOns: [],
        coupons: [],
        pendingEntitlements: [],
        v2: emptyQuoteV2State(),
        schedule,
      })
    )
    expect(snapshot?.schedule?.phases[0]?.label).toBe('Year 2')
  })

  it('is absent from a draft saved before it, and from a template', () => {
    expect(decodeSnapshot(JSON.stringify({ values: {} }))?.schedule).toBeUndefined()
    const template = toTemplatePayload({
      values: {},
      priceComponents: emptyPriceComponentsState(),
      addOns: [],
      coupons: [],
      pendingEntitlements: [],
      v2: emptyQuoteV2State(),
      schedule,
    }) as { schedule?: unknown }
    expect(template.schedule).toBeUndefined()
  })
})
