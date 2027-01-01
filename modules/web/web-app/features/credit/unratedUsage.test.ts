import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import {
  LiveBalanceSchema,
  UnratedKeySchema,
  DimensionValueSchema,
  UnratedMetricUsageSchema,
  WalletSchema,
} from '@/rpc/api/wallets/v1/models_pb'

import { unratedKeyLabel, unratedUsage, unratedUsageTitle } from './unratedUsage'

import type { UnratedMetricUsage } from '@/rpc/api/wallets/v1/models_pb'

const key = (...values: [string, string?][]) =>
  create(UnratedKeySchema, {
    values: values.map(([dimension, value]) => create(DimensionValueSchema, { dimension, value })),
  })
const metric = (id: string, name: string, keys = [key(['region', 'us'])], moreKeys = 0) =>
  create(UnratedMetricUsageSchema, { id, name, keys, moreKeys })
const bandwidth = metric('bm_1', 'Bandwidth')
const tokens = metric('bm_2', 'Tokens', [key(['model', 'gpt-x'])])
const storage = metric('bm_3', 'Storage')

const wallet = (metrics: UnratedMetricUsage[], stale = false) =>
  create(WalletSchema, { live: create(LiveBalanceSchema, { unratedUsage: metrics, stale }) })

describe('unratedUsage', () => {
  it('lists each metric once across wallets', () => {
    expect(unratedUsage([wallet([bandwidth]), wallet([bandwidth, tokens])])).toEqual([
      bandwidth,
      tokens,
    ])
  })

  it('ignores wallets with no live balance or one still updating', () => {
    expect(unratedUsage([create(WalletSchema, {}), wallet([bandwidth], true)])).toEqual([])
  })
})

describe('unratedKeys', () => {
  it('shows a key’s values in the card’s order and names absent ones', () => {
    expect(unratedKeyLabel(key(['region', 'ap'], ['tier']))).toBe('ap · no tier')
    expect(unratedKeyLabel(key(['region', 'us'], ['tier', 'premium']))).toBe('us · premium')
  })

  it('counts the metrics in the title only when there are several', () => {
    expect(unratedUsageTitle([bandwidth])).toBe('Unpriced usage not counted')
    expect(unratedUsageTitle([bandwidth, tokens, storage])).toBe(
      'Unpriced usage not counted · 3 metrics'
    )
  })
})
