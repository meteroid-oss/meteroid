import { create } from '@bufbuild/protobuf'
import { timestampDate } from '@bufbuild/protobuf/wkt'
import { describe, expect, it } from 'vitest'

import { FeatureRequestItemSchema, RequestTargetKind } from '@/rpc/api/featurerequests/v1/models_pb'

import { grantDraft, grantDrafts, isFeature, itemAsk, resolveRequest, trialEnd } from './model'

const item = (id: string, requestedValue?: string, trialDays?: number) =>
  create(FeatureRequestItemSchema, {
    id,
    target: { kind: RequestTargetKind.FEATURE, id: `f_${id}` },
    requestedValue,
    trialDays,
  })

const other = (id: string, kind: RequestTargetKind, trialDays?: number) =>
  create(FeatureRequestItemSchema, { id, target: { kind, id: `t_${id}` }, trialDays })

const now = new Date(2026, 11, 5, 15, 30)

describe('itemAsk', () => {
  it('reads the value and the trial asked for', () => {
    expect(itemAsk(item('a', 'unlimited', 14))).toBe('→ Unlimited · 14-day trial')
    expect(itemAsk(item('a', '500'))).toBe('→ 500')
    expect(itemAsk(item('a'))).toBe('')
  })

  it('names the kind of a plan, an add-on or a product, with its trial', () => {
    expect(itemAsk(other('p', RequestTargetKind.PLAN, 14))).toBe('Plan · 14-day trial')
    expect(itemAsk(other('o', RequestTargetKind.ADD_ON))).toBe('Add-on')
    expect(itemAsk(other('r', RequestTargetKind.PRODUCT))).toBe('Product')
  })
})

describe('grantDraft', () => {
  it('grants by default, prefilled with the value and the trial end', () => {
    expect(grantDraft(item('a', '500', 14), now)).toEqual({
      itemId: 'a',
      grant: true,
      value: '500',
      validUntil: new Date(2026, 11, 19),
    })
    expect(grantDraft(item('b'), now).validUntil).toBeUndefined()
    expect(trialEnd(undefined)).toBeUndefined()
  })

  it('drafts a grant for feature items only', () => {
    const items = [
      other('p', RequestTargetKind.PLAN, 14),
      item('a', '500'),
      other('o', RequestTargetKind.ADD_ON),
    ]
    expect(isFeature(items[0])).toBe(false)
    expect(grantDrafts(items, now).map(g => g.itemId)).toEqual(['a'])
    expect(grantDrafts([other('r', RequestTargetKind.PRODUCT)], now)).toEqual([])
  })
})

describe('resolveRequest', () => {
  const requested = [item('a', '500', 14), item('b'), item('c', '10')]

  it('sends only the items granted, a value only when changed', () => {
    const grants = requested.map(i => grantDraft(i, now))
    grants[1].grant = false
    grants[2].value = '20'
    const req = resolveRequest('fr_1', { kind: 'accept', grants, requested }, '  ', {
      on: false,
      message: 'ignored',
    })
    expect(req.decision.case).toBe('accept')
    const sent = req.decision.case === 'accept' ? req.decision.value.grants : []
    expect(sent.map(g => [g.itemId, g.value])).toEqual([
      ['a', undefined],
      ['c', '20'],
    ])
    expect(timestampDate(sent[0].validUntil!)).toEqual(new Date(2026, 11, 19))
    expect(sent[1].validUntil).toBeUndefined()
    expect(sent.map(g => g.neverEnds)).toEqual([false, true])
    expect(req.note).toBeUndefined()
    expect(req.notifyMessage).toBeUndefined()
  })

  it('accepts with no grant', () => {
    const grants = requested.map(i => ({ ...grantDraft(i, now), grant: false }))
    const req = resolveRequest('fr_1', { kind: 'accept', grants, requested }, '', {
      on: false,
      message: '',
    })
    expect(req.decision.case === 'accept' && req.decision.value.grants).toEqual([])
  })

  it('declines with a note, emailing only when switched on with a message', () => {
    const req = resolveRequest('fr_1', { kind: 'decline' }, ' Not now ', {
      on: true,
      message: ' Sorry ',
    })
    expect(req.decision.case).toBe('decline')
    expect(req.note).toBe('Not now')
    expect(req.notifyMessage).toBe('Sorry')
    expect(
      resolveRequest('fr_1', { kind: 'decline' }, '', { on: true, message: '  ' }).notifyMessage
    ).toBeUndefined()
  })
})
