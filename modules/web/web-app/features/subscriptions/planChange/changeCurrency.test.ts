import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import {
  PlanOptionSchema,
  PlanOverviewSchema,
  PricedOptionSchema,
} from '@/rpc/api/plans/v1/models_pb'
import { SubscriptionDetailsSchema, SubscriptionSchema } from '@/rpc/api/subscriptions/v1/models_pb'
import { PreviewPlanChangeResponseSchema } from '@/rpc/api/subscriptions/v1/subscriptions_pb'

import {
  changeCurrencyOf,
  offerCurrencyOf,
  soldOptionsOf,
  targetCurrencyOf,
} from './changeCurrency'

const monthly = create(PlanOptionSchema, { id: 'm', alias: 'monthly', position: 0 })
const annual = create(PlanOptionSchema, { id: 'a', alias: 'annual', position: 1 })
// Monthly sold in USD only, annual in EUR only.
const split = create(PlanOverviewSchema, {
  options: [annual, monthly],
  pricedOptions: [
    create(PricedOptionSchema, { currency: 'USD', optionId: 'm', amount: '10' }),
    create(PricedOptionSchema, { currency: 'EUR', optionId: 'a', amount: '100' }),
  ],
})

const details = (currency: string, provisional: boolean, planChangeCurrency?: string) =>
  create(SubscriptionDetailsSchema, {
    subscription: create(SubscriptionSchema, { currency, currencyProvisional: provisional }),
    planChangeCurrency,
  })

describe('the currency target plans are offered in', () => {
  it('is its own for a subscription not provisional, whatever the server adds', () => {
    expect(offerCurrencyOf(details('EUR', false, 'USD'))).toBe('EUR')
    expect(offerCurrencyOf(details('EUR', false))).toBe('EUR')
  })

  it("is the server's for a provisional one: its customer's, none when unset", () => {
    expect(offerCurrencyOf(details('EUR', true, 'GBP'))).toBe('GBP')
    expect(offerCurrencyOf(details('EUR', true))).toBeUndefined()
  })
})

describe('the options a change may move to', () => {
  it('are those sold in the currency offered', () => {
    expect(soldOptionsOf(split, 'EUR').map(o => o.id)).toEqual(['a'])
    expect(soldOptionsOf(split, 'GBP')).toEqual([])
  })

  it('are every priced one, by position, with no currency offered', () => {
    expect(soldOptionsOf(split, undefined).map(o => o.id)).toEqual(['m', 'a'])
  })

  it('are all of a plan that bills nothing', () => {
    const free = create(PlanOverviewSchema, { options: [monthly, annual], free: true })
    expect(soldOptionsOf(free, 'GBP').map(o => o.id)).toEqual(['m', 'a'])
  })
})

describe('the currency the change is priced in', () => {
  const state = { currency: 'EUR', targetCurrency: undefined, preview: undefined }

  it("is the subscription's until the server answers", () => {
    expect(targetCurrencyOf(state)).toBe('EUR')
    expect(changeCurrencyOf(state)).toBe('EUR')
  })

  it("is the server's for the target, then the preview's", () => {
    const target = { ...state, targetCurrency: 'USD' }
    expect(targetCurrencyOf(target)).toBe('USD')
    expect(changeCurrencyOf(target)).toBe('USD')
    const previewed = {
      ...target,
      preview: create(PreviewPlanChangeResponseSchema, { currency: 'GBP' }),
    }
    expect(changeCurrencyOf(previewed)).toBe('GBP')
    // An older server answers no currency: the subscription's.
    const older = {
      ...state,
      preview: create(PreviewPlanChangeResponseSchema, {}),
    }
    expect(changeCurrencyOf(older)).toBe('EUR')
  })
})
