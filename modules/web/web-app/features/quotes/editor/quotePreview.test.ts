import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { withPricedLines } from '@/features/quotes/editor/quotePreview'
import { lineKeys } from '@/features/quotes/editor/quoteV2'
import { DetailedQuoteSchema, QuoteComponentSchema } from '@/rpc/api/quotes/v1/models_pb'
import {
  SubscriptionFeeBillingPeriod,
  SubscriptionFeeSchema,
} from '@/rpc/api/subscriptions/v1/models_pb'

import type { QuotePreview } from '@/features/quotes/editor/quotePreview'

const rate = (value: string) =>
  create(SubscriptionFeeSchema, { fee: { case: 'rate', value: { rate: value } } })

const preview = (discount?: number): QuotePreview => ({
  quote: create(DetailedQuoteSchema, {}),
  lines: [
    {
      key: lineKeys.component('seats'),
      id: 'seats',
      name: 'Seats',
      period: SubscriptionFeeBillingPeriod.MONTHLY,
      fee: rate('50'),
    },
  ],
  discounts: new Map(discount === undefined ? [] : [[lineKeys.component('seats'), discount]]),
})

const priced = {
  components: [
    create(QuoteComponentSchema, {
      priceComponentId: 'seats',
      name: 'Seats',
      fee: rate('40'),
      listFee: rate('50'),
      discountPercent: '20',
    }),
  ],
}

describe('withPricedLines', () => {
  it('bills a discounted line at the fee the server discounted', () => {
    const [line] = withPricedLines(preview(20), priced).lines
    expect(line.fee).toEqual(rate('40'))
    expect(line.listFee).toEqual(rate('50'))
    expect(line.discountPercent).toBe('20')
  })

  it('keeps the list price until the server priced the discount as edited', () => {
    expect(withPricedLines(preview(10), priced).lines[0].fee).toEqual(rate('50'))
    expect(withPricedLines(preview(), priced).lines[0].discountPercent).toBeUndefined()
  })
})
