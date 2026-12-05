import { describe, expect, it } from 'vitest'

import {
  planChangeItem,
  planChangeLabel,
  planChangeTarget,
  planChangeTitle,
} from './scheduledPlanChange'

const toV2 = { newPlanId: 'plan_pro', newPlanName: 'Pro', newPlanVersion: 2 }
const toScale = { newPlanId: 'plan_scale', newPlanName: 'Scale', newPlanVersion: 1 }

describe('scheduled plan change', () => {
  it('names another version of the plan held by its version', () => {
    expect(planChangeTarget(toV2, 'plan_pro')).toEqual({ versionMove: true, name: 'v2' })
    expect(planChangeLabel(toV2, 'plan_pro')).toBe('Moves to v2')
    expect(planChangeTitle(toV2, 'plan_pro', 'Jan 4')).toBe('Moves to v2 on Jan 4')
    expect(planChangeItem(toV2, 'plan_pro')).toBe('Move to v2')
  })

  it('names another plan by its name', () => {
    expect(planChangeTarget(toScale, 'plan_pro')).toEqual({ versionMove: false, name: 'Scale' })
    expect(planChangeLabel(toScale, 'plan_pro')).toBe('Changes to Scale')
    expect(planChangeTitle(toScale, 'plan_pro', 'Jan 4')).toBe(
      'Plan change to Scale scheduled for Jan 4'
    )
    expect(planChangeItem(toScale, 'plan_pro')).toBe('Plan change to "Scale"')
    expect(planChangeItem(toV2, undefined)).toBe('Plan change to "Pro"')
  })

  it('falls back when the target is not described', () => {
    expect(planChangeTarget({ newPlanId: 'plan_pro' }, 'plan_pro').name).toBe('a new version')
    expect(planChangeLabel({}, 'plan_pro')).toBe('Changes to a new plan')
  })
})
