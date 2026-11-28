import { describe, expect, it } from 'vitest'

import { formatCurrencyNoRounding } from '@/utils/numbers'

import { parseRevisionDocument } from './revisionDocument'

describe('parseRevisionDocument trial', () => {
  it('reads a trial decided at the end', () => {
    const summary = parseRevisionDocument(
      JSON.stringify({ trial_duration_days: 14, trial_free: true, trial_end_action: 'MANUAL' })
    )
    expect(summary?.trialDays).toBe(14)
    expect(summary?.trialManual).toBe(true)
  })

  it('reads a document without an end action as converting', () => {
    const summary = parseRevisionDocument(JSON.stringify({ trial_duration_days: 14 }))
    expect(summary?.trialManual).toBe(false)
  })
})

describe('parseRevisionDocument offer', () => {
  const grants = [
    {
      grant_id: 'g1',
      kind: 'discount',
      window: { from: 'billing_start', duration: { type: 'months', months: 3 } },
      label: '20% off',
      gives: { type: 'percent_off', percent: '20.00', add_ons: 0 },
    },
    {
      grant_id: 'g2',
      kind: 'credit',
      window: { from: 'start', duration: { type: 'days', days: 30 } },
      label: '€25 credit',
      gives: { type: 'credit', amount: '25', currency: 'EUR', subscription_only: true },
    },
    {
      grant_id: 'g3',
      kind: 'entitlement',
      window: { from: 'start', duration: { type: 'until_billing_starts' } },
      label: 'SSO · enabled',
      gives: { type: 'entitlement', feature: 'SSO', value: { type: 'enabled' } },
    },
    {
      grant_id: 'g4',
      kind: 'add_on',
      window: { from: 'start', duration: { type: 'forever' } },
      label: 'Seats × 2 · free',
      gives: { type: 'add_on', add_on: 'Seats', quantity: 2, kept: true },
    },
  ]

  it('reads the offer the quote gives, each grant worded with its window', () => {
    const summary = parseRevisionDocument(
      JSON.stringify({ offer: { offer_id: 'o1', name: 'Launch', grants } })
    )
    expect(summary?.offer?.name).toBe('Launch')
    expect(summary?.offer?.grants).toEqual([
      { kind: 'discount', gives: '20% off', window: '3 months from billing' },
      {
        kind: 'credit',
        gives: `${formatCurrencyNoRounding('25', 'EUR')} credit · this subscription`,
        window: '30 days from start',
      },
      { kind: 'entitlement', gives: 'SSO · enabled', window: 'until the trial ends' },
      { kind: 'addOn', gives: 'Seats × 2 · free, then paid', window: 'forever' },
    ])
  })

  it('falls back on the recorded label for a grant it cannot word', () => {
    const summary = parseRevisionDocument(
      JSON.stringify({
        offer: {
          offer_id: 'o1',
          name: 'Launch',
          grants: [{ kind: 'discount', window: {}, label: '10% off', gives: { type: 'later' } }],
        },
      })
    )
    expect(summary?.offer?.grants[0]?.gives).toBe('10% off')
  })

  it('reads a document recorded without an offer as giving none', () => {
    expect(parseRevisionDocument(JSON.stringify({}))?.offer).toBeUndefined()
  })

  it('reads a code giving an offer by the offer, without a duration', () => {
    const summary = parseRevisionDocument(
      JSON.stringify({
        coupons: [
          {
            code: 'LAUNCH',
            recurring_value: null,
            offer: { offer_id: 'o1', name: 'Launch', grants: grants.slice(0, 1) },
          },
          { code: 'TEN', discount: { Percentage: '10' }, recurring_value: 1 },
        ],
      })
    )
    const [offerCoupon, discountCoupon] = summary?.coupons ?? []
    expect(offerCoupon).toMatchObject({ code: 'LAUNCH', discount: 'Launch', duration: undefined })
    expect(offerCoupon?.offer?.grants).toEqual([
      { kind: 'discount', gives: '20% off', window: '3 months from billing' },
    ])
    expect(discountCoupon).toMatchObject({ discount: '10% off', duration: 'Once', offer: undefined })
  })
})
