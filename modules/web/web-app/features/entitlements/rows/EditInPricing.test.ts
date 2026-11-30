import { describe, expect, it } from 'vitest'

import { pricingPath } from './EditInPricing'

describe('the pricing a grant links to', () => {
  it("opens a plan version's page at its pricing, a draft at the draft", () => {
    const owner = { case: 'planVersionId', value: 'pv_1' } as const
    expect(pricingPath('/acme/sandbox', owner, { localId: 'growth', version: 3 })).toBe(
      '/acme/sandbox/plans/growth/3#pricing'
    )
    expect(pricingPath('/acme/sandbox', owner, { localId: 'growth', version: 'draft' })).toBe(
      '/acme/sandbox/plans/growth/draft#pricing'
    )
    expect(pricingPath('/acme/sandbox', owner)).toBeUndefined()
  })

  it("opens an add-on's panel, where its prices are", () => {
    expect(pricingPath('/acme/sandbox', { case: 'addOnId', value: 'ao_1' })).toBe(
      '/acme/sandbox/addons/ao_1'
    )
  })

  it('links nowhere for another owner', () => {
    expect(pricingPath('/acme/sandbox', { case: 'customerId', value: 'c_1' })).toBeUndefined()
  })
})
