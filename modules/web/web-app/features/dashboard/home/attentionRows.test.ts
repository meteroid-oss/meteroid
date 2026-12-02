import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { coreAttentionWithheld, readsCoreAttention } from '@/features/dashboard/home/attentionRows'
import { HomeAttentionResponseSchema, HomeAttentionRowKey } from '@/rpc/api/stats/v1/home_pb'

const holding =
  (...perms: string[]) =>
  (perm: string) =>
    perms.includes(perm)

const withholding = (...withheld: HomeAttentionRowKey[]) =>
  create(HomeAttentionResponseSchema, { currency: 'EUR', withheld })

describe('readsCoreAttention', () => {
  it('reads core rows with any of their permissions', () => {
    expect(readsCoreAttention(holding('billing:invoices:read'), true)).toBe(true)
    expect(readsCoreAttention(holding('developers:read'), false)).toBe(true)
    expect(readsCoreAttention(holding('analytics:read'), true)).toBe(false)
  })

  it('leaves out the rows Express does not show', () => {
    expect(readsCoreAttention(holding('events:read', 'billing:quotes:read'), true)).toBe(true)
    expect(readsCoreAttention(holding('events:read', 'billing:quotes:read'), false)).toBe(false)
  })
})

describe('coreAttentionWithheld', () => {
  const allButQuotesAndEvents = [
    HomeAttentionRowKey.AT_STAKE,
    HomeAttentionRowKey.FAILED_PAYMENTS,
    HomeAttentionRowKey.OVERDUE,
    HomeAttentionRowKey.BLOCKED_DRAFTS,
    HomeAttentionRowKey.FAILING_WEBHOOKS,
    HomeAttentionRowKey.TRIALS_ENDING,
    HomeAttentionRowKey.CANCELLING,
  ]

  it('is false when nothing is withheld', () => {
    expect(coreAttentionWithheld(withholding(), true)).toBe(false)
  })

  it('is true only when every row the organization shows is withheld', () => {
    const data = withholding(...allButQuotesAndEvents)
    expect(coreAttentionWithheld(data, true)).toBe(false)
    expect(coreAttentionWithheld(data, false)).toBe(true)
  })
})
