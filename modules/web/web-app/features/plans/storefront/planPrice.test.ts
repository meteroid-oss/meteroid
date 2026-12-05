import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import {
  PlanOptionSchema,
  PlanOverviewSchema,
  PricedOptionSchema,
} from '@/rpc/api/plans/v1/models_pb'

import { pricedIn, sellsIn, soldCurrencies } from './planPrice'

const monthly = create(PlanOptionSchema, { id: 'm', alias: 'monthly', name: 'Monthly' })

describe('a plan with nothing priced', () => {
  const free = create(PlanOverviewSchema, { options: [monthly], unpriced: true, free: true })

  it('sells, free, in every currency', () => {
    expect(sellsIn(free, 'EUR')).toBe(true)
    expect(soldCurrencies(free, ['USD', 'EUR'])).toEqual(['USD', 'EUR'])
    expect(pricedIn(free, 'EUR', undefined)?.priced).toMatchObject({
      currency: 'EUR',
      optionId: 'm',
      amount: '0',
    })
  })
})

describe('a plan priced in USD only', () => {
  const usd = create(PlanOverviewSchema, {
    options: [monthly],
    pricedOptions: [create(PricedOptionSchema, { currency: 'USD', optionId: 'm', amount: '0' })],
    free: true,
  })

  it('is not sold in EUR, even when free in USD', () => {
    expect(sellsIn(usd, 'USD')).toBe(true)
    expect(sellsIn(usd, 'EUR')).toBe(false)
    expect(soldCurrencies(usd, ['USD', 'EUR'])).toEqual(['USD'])
    expect(pricedIn(usd, 'EUR', undefined)).toBeUndefined()
  })
})
