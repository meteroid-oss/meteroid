import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import {
  creditChanges,
  creditInputs,
  creditSection,
  noCreditsGrant,
} from '@/features/entitlements/creditGrants'
import { CreditGrantLock, CreditGrantSchema } from '@/rpc/api/entitlements/v1/models_pb'

import { type RowSaveSteps, planRowSave, runRowSave, savedFeatureOff } from './rowSave'

import type { CreditChange } from '@/features/entitlements/creditGrants'
import type { Owner } from '@/features/entitlements/model'

const version: Owner = { case: 'planVersionId', value: 'pv_1' }
const addOn: Owner = { case: 'addOnId', value: 'ao_1' }
const editable = {
  varies: false,
  paid: false,
  charges: 1,
  editable: true,
  lock: CreditGrantLock.UNSPECIFIED,
}

const withCycle = create(CreditGrantSchema, {
  featureId: 'emails',
  owner: { EntityId: version },
  perCycle: { ...editable, amount: '1000' },
  once: { ...editable, charges: 0 },
})

/** What a save of the drawer sends, from its credit fields. */
const changesOf = (grant: typeof withCycle, fields: Parameters<typeof creditInputs>[1]) =>
  creditChanges(grant, creditInputs(creditSection(grant), fields), 0).changes

const recorder = (refuse?: (step: string) => boolean) => {
  const calls: string[] = []
  const steps: RowSaveSteps = {
    writeRow: async write => {
      calls.push(write)
      if (refuse?.(write)) throw new Error('refused')
    },
    writeCredits: async (change: CreditChange) => {
      const call = `credits:${change.period}:${change.amount ?? 'remove'}`
      calls.push(call)
      if (refuse?.(call)) throw new Error('refused')
    },
  }
  return { calls, steps }
}

describe('what saving the drawer sends', () => {
  const credit = { creditsWriteRow: true }

  it('writes only the credits for a new row with credits: they write its on row', () => {
    const draft = noCreditsGrant('emails', version, true)
    const credits = changesOf(draft, { creditsNew: '1000', creditPeriod: 'cycle' })
    expect(planRowSave({ hasRow: false, rowDirty: false, credits, ...credit })).toEqual({
      credits: [{ period: 'cycle', amount: '1000' }],
      row: 'none',
    })
  })

  it('writes the credits, then the row they wrote, for a new row whose own fields changed', () => {
    const draft = noCreditsGrant('emails', version, true)
    const credits = changesOf(draft, { creditsNew: '1000', creditPeriod: 'cycle' })
    expect(planRowSave({ hasRow: false, rowDirty: true, credits, ...credit }).row).toBe('update')
  })

  it('writes only the credits when only the amount changed', () => {
    const credits = changesOf(withCycle, { creditsCycle: '1500' })
    expect(planRowSave({ hasRow: true, rowDirty: false, credits, ...credit })).toEqual({
      credits: [{ period: 'cycle', amount: '1500' }],
      row: 'none',
    })
  })

  it('writes the credits, then the row, when both changed', () => {
    const credits = changesOf(withCycle, { creditsCycle: '1500' })
    expect(planRowSave({ hasRow: true, rowDirty: true, credits, ...credit })).toEqual({
      credits: [{ period: 'cycle', amount: '1500' }],
      row: 'update',
    })
  })

  it('writes only the row when the amount is unchanged', () => {
    const credits = changesOf(withCycle, { creditsCycle: '1,000' })
    expect(planRowSave({ hasRow: true, rowDirty: false, credits, ...credit })).toEqual({
      credits: [],
      row: 'update',
    })
    expect(planRowSave({ hasRow: false, rowDirty: false, credits, ...credit })).toEqual({
      credits: [],
      row: 'create',
    })
  })

  it('creates the row after a removal, which writes none', () => {
    expect(
      planRowSave({ hasRow: false, rowDirty: false, credits: [{ period: 'cycle' }], ...credit }).row
    ).toBe('create')
  })

  it('creates the row where credits write none, e.g. outside a plan version or add-on', () => {
    const credits = [{ period: 'cycle' as const, amount: '10' }]
    expect(
      planRowSave({ hasRow: false, rowDirty: false, credits, creditsWriteRow: false }).row
    ).toBe('create')
  })

  it('removes the credits of an emptied period', () => {
    expect(changesOf(withCycle, { creditsCycle: '' })).toEqual([{ period: 'cycle' }])
  })

  it('writes both periods, the new one from the new amount', () => {
    const credits = changesOf(withCycle, {
      creditsCycle: '1200',
      creditsNew: '50',
      creditPeriod: 'once',
    })
    expect(credits).toEqual([
      { period: 'cycle', amount: '1200' },
      { period: 'once', amount: '50' },
    ])
  })

  it("writes an add-on credit pack's amount in its own period only", () => {
    const pack = create(CreditGrantSchema, {
      featureId: 'emails',
      owner: { EntityId: addOn },
      once: { ...editable, amount: '500', paid: true },
      perCycle: { ...editable, charges: 0, editable: false, lock: CreditGrantLock.ADD_ON },
    })
    expect(changesOf(pack, { creditsOnce: '750' })).toEqual([{ period: 'once', amount: '750' }])
    expect(
      changesOf(pack, { creditsOnce: '500', creditsNew: '100', creditPeriod: 'cycle' })
    ).toEqual([])
  })

  it('writes no credits on an add-on whose charge is no credit pack', () => {
    const fee = noCreditsGrant('emails', addOn, true)
    expect(changesOf(fee, { creditsNew: '500', creditPeriod: 'once' })).toEqual([])
    expect(changesOf(fee, { creditsNew: '500', creditPeriod: 'cycle' })).toEqual([])
  })
})

describe('running a save', () => {
  const both: CreditChange[] = [
    { period: 'cycle', amount: '1200' },
    { period: 'once', amount: '50' },
  ]

  it('writes each period in order, then the row', async () => {
    const { calls, steps } = recorder()
    expect(await runRowSave({ credits: both, row: 'update' }, steps)).toEqual({ ok: true })
    expect(calls).toEqual(['credits:cycle:1200', 'credits:once:50', 'update'])
  })

  it('leaves nothing written when the first credits are refused', async () => {
    const { calls, steps } = recorder(call => call === 'credits:cycle:1200')
    const result = await runRowSave({ credits: both, row: 'update' }, steps)
    expect(result).toMatchObject({ ok: false, step: 'credits', period: 'cycle' })
    expect(calls).toEqual(['credits:cycle:1200'])
  })

  it('stops at a refused period, before the row', async () => {
    const { calls, steps } = recorder(call => call === 'credits:once:50')
    expect(await runRowSave({ credits: both, row: 'create' }, steps)).toMatchObject({
      ok: false,
      step: 'credits',
      period: 'once',
    })
    expect(calls).toEqual(['credits:cycle:1200', 'credits:once:50'])
  })

  it('reports a refused row after its credits', async () => {
    const { calls, steps } = recorder(call => call === 'update')
    expect(await runRowSave({ credits: both.slice(0, 1), row: 'update' }, steps)).toMatchObject({
      ok: false,
      step: 'row',
    })
    expect(calls).toEqual(['credits:cycle:1200', 'update'])
  })

  it('skips the row when only the credits changed', async () => {
    const { calls, steps } = recorder()
    await runRowSave({ credits: [{ period: 'once' }], row: 'none' }, steps)
    expect(calls).toEqual(['credits:once:remove'])
  })
})

describe('credits saved on a feature that is off', () => {
  it("take the server's word when no row was written after them", () => {
    expect(savedFeatureOff({ creditsFeatureOff: true, rowWritten: false, rowOff: false })).toBe(
      true
    )
    expect(savedFeatureOff({ creditsFeatureOff: false, rowWritten: false, rowOff: true })).toBe(
      false
    )
    expect(
      savedFeatureOff({ creditsFeatureOff: undefined, rowWritten: false, rowOff: false })
    ).toBe(false)
  })

  it('take the value of the row written after them', () => {
    expect(savedFeatureOff({ creditsFeatureOff: false, rowWritten: true, rowOff: true })).toBe(true)
    expect(savedFeatureOff({ creditsFeatureOff: true, rowWritten: true, rowOff: false })).toBe(
      false
    )
  })
})
