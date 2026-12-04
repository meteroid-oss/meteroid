import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import {
  PlanOptionSchema,
  PlanOverviewSchema,
  PlanStatus,
  PricedOptionSchema,
} from '@/rpc/api/plans/v1/models_pb'

import { switchChoices } from './switchChoices'

const option = (id: string, alias: string, name: string, hidden = false) =>
  create(PlanOptionSchema, { id, alias, name, hidden })
const priced = (optionId: string, currency: string) =>
  create(PricedOptionSchema, { optionId, currency })

const plan = (
  name: string,
  rank: number | undefined,
  options: ReturnType<typeof option>[],
  pricedOptions: ReturnType<typeof priced>[],
  planStatus = PlanStatus.ACTIVE
) =>
  create(PlanOverviewSchema, {
    id: name,
    name,
    selfServiceRank: rank,
    planStatus,
    options,
    pricedOptions,
  })

describe('switchChoices', () => {
  const starter = plan(
    'Starter',
    1,
    [option('s-m', 'monthly', 'Monthly')],
    [priced('s-m', 'USD'), priced('s-m', 'EUR')]
  )
  const pro = plan(
    'Pro',
    2,
    [option('p-m', 'monthly', 'Monthly'), option('p-a', 'annual', 'Yearly')],
    [priced('p-m', 'USD'), priced('p-a', 'USD')]
  )

  it('lists each alias and currency once, with the plans selling it, in ladder order', () => {
    const { options, currencies } = switchChoices([pro, starter])
    expect(options).toEqual([
      { value: 'monthly', label: 'Monthly', plans: ['Starter', 'Pro'] },
      { value: 'annual', label: 'Yearly', plans: ['Pro'] },
    ])
    expect(currencies).toEqual([
      { value: 'USD', label: 'USD', plans: ['Starter', 'Pro'] },
      { value: 'EUR', label: 'EUR', plans: ['Starter'] },
    ])
  })

  it('leaves out hidden options, plans off the ladder and plans not live', () => {
    const secret = plan(
      'Secret',
      3,
      [option('x-m', 'monthly', 'Monthly'), option('x-h', 'partner', 'Partner', true)],
      [priced('x-h', 'GBP')]
    )
    const unranked = plan('Unranked', undefined, [option('u', 'weekly', 'Weekly')], [
      priced('u', 'USD'),
    ])
    const inactive = plan(
      'Inactive',
      4,
      [option('i', 'daily', 'Daily')],
      [priced('i', 'JPY')],
      PlanStatus.INACTIVE
    )
    const { options, currencies } = switchChoices([secret, unranked, inactive])
    expect(options).toEqual([])
    expect(currencies).toEqual([])
  })
})
