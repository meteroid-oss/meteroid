import { create } from '@bufbuild/protobuf'
import { Code, ConnectError } from '@connectrpc/connect'
import { describe, expect, it } from 'vitest'

import { SAME_OPTION, THIS_PLAN } from '@/features/plans/trial/trialTerms'
import {
  TrialAtEnd_Kind,
  TrialTermsSchema,
  TrialWithoutCard_Kind,
} from '@/rpc/api/plans/v1/models_pb'

import {
  chosenOfferTrial,
  offerRequest,
  ownTrialChoice,
  ownTrialSchema,
  pickStartOffer,
  startOfferIssue,
  trialDaysOf,
  trialEndNote,
  trialEndOf,
  trialInDays,
  trialRefusal,
  trialRequest,
  trialReviewNote,
} from './trial'

import type { TrialEnd } from './trial'

const converts: TrialEnd = {
  atEnd: 'convert',
  atEndOption: SAME_OPTION,
  withoutCard: 'await_payment',
  withoutCardOption: SAME_OPTION,
}

describe('trialRequest', () => {
  it('leaves the chosen offer’s trial to the offer asked', () => {
    expect(trialRequest({ trialMode: 'plan' })).toBeUndefined()
    expect(trialRequest({ trialMode: 'plan', startOfferMode: 'plan' })).toBeUndefined()
    expect(trialRequest({ trialMode: 'plan', startOfferMode: 'none' })).toBeUndefined()
  })

  it('asks none', () => {
    expect(trialRequest({ trialMode: 'none' })).toEqual({ trial: { case: 'none', value: true } })
  })

  it('leaves a catalog offer’s own trial to the offer named, or asks none', () => {
    expect(
      trialRequest({ trialMode: 'plan', startOfferMode: 'catalog', startOfferId: 'ofr_1' })
    ).toBeUndefined()
    expect(trialRequest({ trialMode: 'none', startOfferMode: 'catalog' })).toEqual({
      trial: { case: 'none', value: true },
    })
  })

  it('sends a custom trial by days or end date, with its features, and no freeness', () => {
    expect(
      trialRequest({ trialMode: 'custom', trialDuration: 30, trialFeaturesOf: THIS_PLAN })
    ).toEqual({
      trial: { case: 'custom', value: { length: { case: 'days', value: 30 }, ownFeatures: true } },
    })
    expect(
      trialRequest({
        trialMode: 'custom',
        trialDuration: 30,
        trialUntil: new Date(2026, 11, 15),
        trialFeaturesOf: 'plan_pro',
      })
    ).toEqual({
      trial: {
        case: 'custom',
        value: { length: { case: 'until', value: '2026-12-15' }, trialPlanId: 'plan_pro' },
      },
    })
    expect(trialRequest({ trialMode: 'custom', trialDuration: 7 })).toEqual({
      trial: { case: 'custom', value: { length: { case: 'days', value: 7 } } },
    })
  })
})

describe('offerRequest', () => {
  it('leaves the plan’s start offer to the default: given unless the customer already had it', () => {
    expect(offerRequest({})).toBeUndefined()
    expect(offerRequest({ startOfferMode: 'plan' })).toBeUndefined()
  })

  it('asks none, or a catalog offer once picked', () => {
    expect(offerRequest({ startOfferMode: 'none' })).toEqual({
      offer: { case: 'none', value: true },
    })
    expect(offerRequest({ startOfferMode: 'catalog', startOfferId: 'ofr_1' })).toEqual({
      offer: { case: 'offerId', value: 'ofr_1' },
    })
  })

  it('never reads a catalog offer not picked as the plan’s', () => {
    expect(offerRequest({ startOfferMode: 'catalog' })).toEqual({
      offer: { case: 'offerId', value: '' },
    })
  })
})

describe('startOfferIssue', () => {
  it('asks for an offer in catalog mode until one is picked', () => {
    expect(startOfferIssue({ startOfferMode: 'catalog' })).toBe('Pick an offer')
    expect(startOfferIssue({ startOfferMode: 'catalog', startOfferId: 'ofr_1' })).toBeUndefined()
    expect(startOfferIssue({ startOfferMode: 'plan' })).toBeUndefined()
    expect(startOfferIssue({ startOfferMode: 'none' })).toBeUndefined()
  })
})

describe('chosenOfferTrial', () => {
  const reverse = create(TrialTermsSchema, { durationDays: 14, trialPlanId: 'plan_pro' })
  const catalog = create(TrialTermsSchema, { durationDays: 30 })

  it('gives a free plan’s reverse trial as any plan’s', () => {
    expect(chosenOfferTrial({ startOfferMode: 'plan', planTrial: reverse })).toBe(reverse)
  })

  it('gives none when the customer already had the plan’s offer, or without an offer', () => {
    expect(chosenOfferTrial({ planTrial: reverse, withheld: true })).toBeUndefined()
    expect(chosenOfferTrial({ startOfferMode: 'none', planTrial: reverse })).toBeUndefined()
  })

  it('gives a catalog offer’s in place of the plan’s', () => {
    expect(
      chosenOfferTrial({ startOfferMode: 'catalog', planTrial: reverse, catalogTrial: catalog })
    ).toBe(catalog)
  })
})

describe('a trial of its own’s end', () => {
  it('is sent when set, as the plan editor writes it', () => {
    const request = trialRequest({
      trialMode: 'custom',
      trialDuration: 14,
      trialEnd: {
        ...converts,
        atEnd: 'switch',
        atEndPlanVersionId: 'pv_free',
      },
    })
    expect(request?.trial).toEqual({
      case: 'custom',
      value: expect.objectContaining({
        length: { case: 'days', value: 14 },
        atEnd: { kind: TrialAtEnd_Kind.SWITCH, planVersionId: 'pv_free', option: undefined },
        missingPaymentMethod: expect.objectContaining({
          kind: TrialWithoutCard_Kind.AWAIT_PAYMENT,
        }),
      }),
    })
    const cancels = trialRequest({
      trialMode: 'custom',
      trialDuration: 14,
      trialEnd: { ...converts, withoutCard: 'cancel' },
    })
    expect(cancels?.trial).toEqual({
      case: 'custom',
      value: expect.objectContaining({
        atEnd: expect.objectContaining({ kind: TrialAtEnd_Kind.CONVERT }),
        missingPaymentMethod: expect.objectContaining({ kind: TrialWithoutCard_Kind.CANCEL }),
      }),
    })
  })

  it('is the offer’s when unset: nothing sent', () => {
    const request = trialRequest({ trialMode: 'custom', trialDuration: 14 })
    expect(request?.trial?.value).not.toHaveProperty('atEnd')
    expect(request?.trial?.value).not.toHaveProperty('missingPaymentMethod')
  })

  it('is read from an offer’s trial, convert and await payment without one', () => {
    expect(trialEndOf(undefined)).toEqual(expect.objectContaining(converts))
    expect(
      trialEndOf(
        create(TrialTermsSchema, {
          durationDays: 7,
          atEnd: { kind: TrialAtEnd_Kind.CANCEL },
        })
      ).atEnd
    ).toBe('cancel')
  })

  it('is named when it does more than convert', () => {
    const name = (id?: string) => (id === 'pv_free' ? 'Free' : undefined)
    expect(trialEndNote(converts, name)).toBeUndefined()
    expect(trialEndNote({ ...converts, atEnd: 'manual' }, name)).toBe('decided at the end')
    expect(trialEndNote({ ...converts, atEnd: 'cancel' }, name)).toBe('cancels at the end')
    expect(
      trialEndNote({ ...converts, atEnd: 'switch', atEndPlanVersionId: 'pv_free' }, name)
    ).toBe('switches to Free at the end')
    expect(trialEndNote({ ...converts, withoutCard: 'cancel' }, name)).toBe('no card → cancels')
  })
})

describe('trialReviewNote', () => {
  const name = () => undefined

  it('says when billing starts, then the end as the trial card does', () => {
    const cancels = trialEndNote({ ...converts, atEnd: 'cancel' }, name)
    expect(trialReviewNote('Dec 15, 2026', cancels)).toBe(
      'billing starts Dec 15, 2026 · cancels at the end'
    )
    expect(trialReviewNote('after 14 days', 'no card → cancels')).toBe(
      'billing starts after 14 days · no card → cancels'
    )
  })

  it('says only when billing starts for a trial that converts, or a free plan’s', () => {
    expect(trialReviewNote('Dec 15, 2026', trialEndNote(converts, name))).toBe(
      'billing starts Dec 15, 2026'
    )
    expect(trialReviewNote('Dec 15, 2026', undefined)).toBe('billing starts Dec 15, 2026')
  })
})

describe('trialDaysOf', () => {
  const start = new Date(2026, 11, 1, 15, 30)

  it('counts a trial until a date from the start, its end excluded', () => {
    expect(trialDaysOf({ trialMode: 'custom', trialUntil: new Date(2026, 11, 15) }, start)).toBe(14)
  })

  it('takes its own days, the offer’s, or none', () => {
    const offer = create(TrialTermsSchema, { durationDays: 30 })
    expect(trialDaysOf({ trialMode: 'custom', trialDuration: 7 }, start, offer)).toBe(7)
    expect(trialDaysOf({ trialMode: 'plan' }, start, offer)).toBe(30)
    expect(trialDaysOf({ trialMode: 'plan' }, start)).toBe(0)
    expect(trialDaysOf({ trialMode: 'none', trialDuration: 7 }, start, offer)).toBe(0)
  })
})

describe('trialInDays', () => {
  const start = new Date(2026, 11, 1)

  it('turns an end date into the days it lasts from the start', () => {
    const inDays = trialInDays({ trialMode: 'custom', trialUntil: new Date(2026, 11, 22) }, start)
    expect(inDays).toEqual({ trialMode: 'custom', trialDuration: 21, trialUntil: undefined })
    expect(trialRequest(inDays)?.trial).toEqual({
      case: 'custom',
      value: expect.objectContaining({ length: { case: 'days', value: 21 } }),
    })
  })

  it('leaves a trial in days, the offer’s and none as they are', () => {
    const days = { trialMode: 'custom' as const, trialDuration: 7 }
    expect(trialInDays(days, start)).toBe(days)
    const plan = { trialMode: 'plan' as const }
    expect(trialInDays(plan, start)).toBe(plan)
  })
})

describe('trialRefusal', () => {
  it('reads the server’s refusal of a trial already had', () => {
    const refused = new ConnectError(
      'the customer has already had this trial (Pro trial)',
      Code.InvalidArgument
    )
    expect(trialRefusal(refused)).toBe('the customer has already had this trial (Pro trial)')
    const offerRefused = new ConnectError(
      'the customer has already had this offer (Launch)',
      Code.FailedPrecondition
    )
    expect(trialRefusal(offerRefused)).toBe('the customer has already had this offer (Launch)')
    expect(trialRefusal(new ConnectError('no such plan', Code.InvalidArgument))).toBeUndefined()
    expect(trialRefusal(null)).toBeUndefined()
  })
})

describe('a trial of its own, until a date', () => {
  const offered = { days: 14, featuresOf: THIS_PLAN, end: converts }

  it('is kept as its end date, with no days', () => {
    const until = new Date(2027, 0, 20)
    expect(ownTrialChoice({ ...offered, until }, offered)).toEqual(
      expect.objectContaining({ trialMode: 'custom', trialUntil: until, trialDuration: undefined })
    )
    expect(trialRequest(ownTrialChoice({ ...offered, until }, offered))?.trial).toEqual({
      case: 'custom',
      value: expect.objectContaining({ length: { case: 'until', value: '2027-01-20' } }),
    })
  })

  it('in days, is the offer’s again when it matches it, else its own', () => {
    expect(ownTrialChoice(offered, offered).trialMode).toBe('plan')
    expect(ownTrialChoice({ ...offered, days: 21 }, offered)).toEqual(
      expect.objectContaining({ trialMode: 'custom', trialDuration: 21, trialUntil: undefined })
    )
  })

  it('ends after the start date, and needs one picked', () => {
    const start = new Date(2027, 0, 10, 15, 30)
    const form = {
      days: '',
      featuresOf: THIS_PLAN,
      card: 'required',
      ...converts,
      length: 'until',
    }
    const schema = ownTrialSchema(start)
    expect(schema.safeParse({ ...form, until: new Date(2027, 0, 11) }).success).toBe(true)
    expect(schema.safeParse({ ...form, until: new Date(2027, 0, 10) }).success).toBe(false)
    expect(schema.safeParse(form).success).toBe(false)
    expect(schema.safeParse({ ...form, length: 'days', days: 7 }).success).toBe(true)
    expect(schema.safeParse({ ...form, length: 'days', days: '' }).success).toBe(false)
  })
})

describe('a start offer picked', () => {
  // A plan without a start offer starts with no trial: picking an offer with one must give it.
  const noTrialYet = { startOfferMode: 'none' as const, trialMode: 'none' as const }

  it('gives a catalog offer’s trial, asked as the offer’s, never as none', () => {
    const choice = { ...noTrialYet, ...pickStartOffer({ mode: 'catalog', id: 'ofr_1' }, true) }
    expect(choice).toEqual(
      expect.objectContaining({
        startOfferMode: 'catalog',
        startOfferId: 'ofr_1',
        trialMode: 'plan',
      })
    )
    expect(offerRequest(choice)).toEqual({ offer: { case: 'offerId', value: 'ofr_1' } })
    expect(trialRequest(choice)).toBeUndefined()
  })

  it('replaces a trial of its own with the offer’s', () => {
    const choice = {
      startOfferMode: 'none' as const,
      trialMode: 'custom' as const,
      trialDuration: 30,
      trialEnd: converts,
      ...pickStartOffer({ mode: 'catalog', id: 'ofr_1' }, true),
    }
    expect(choice).toEqual(
      expect.objectContaining({ trialMode: 'plan', trialDuration: undefined, trialEnd: undefined })
    )
  })

  it('keeps the trial chosen when the offer has none', () => {
    const choice = {
      ...noTrialYet,
      trialMode: 'custom' as const,
      trialDuration: 30,
      ...pickStartOffer({ mode: 'catalog', id: 'ofr_2' }, false),
    }
    expect(choice).toEqual(expect.objectContaining({ trialMode: 'custom', trialDuration: 30 }))
  })

  it('gives the plan’s trial back when the plan’s offer is picked again', () => {
    const choice = { ...noTrialYet, ...pickStartOffer({ mode: 'plan' }, true) }
    expect(choice).toEqual(
      expect.objectContaining({
        startOfferMode: 'plan',
        startOfferId: undefined,
        trialMode: 'plan',
      })
    )
    expect(offerRequest(choice)).toBeUndefined()
    expect(trialRequest(choice)).toBeUndefined()
  })
})
