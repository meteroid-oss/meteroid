import { atomWithReset } from 'jotai/utils'

import { ComponentChoice } from '@/pages/tenants/subscription/changePlan/componentChoices'
import {
  PlanChangeApplyMode,
  PreviewPlanChangeResponse,
} from '@/rpc/api/subscriptions/v1/subscriptions_pb'

export interface ChangePlanState {
  subscriptionId: string
  currentPlanVersionId: string
  currentPlanName: string
  currency: string
  /** The currency target plans are offered in; unset: any (`offerCurrencyOf`). */
  offerCurrency?: string
  /** The currency the server prices the change to the target, and option, in. */
  targetCurrency?: string
  /** The alias of the plan option the subscription bought, when it still exists. */
  currentOption?: string
  targetPlanVersionId?: string
  targetPlanName?: string
  /** The alias of the target version's option bought; unset when it has none. */
  option?: string
  /** `option` was picked by hand for the target: the server's choice no longer replaces it. */
  optionPicked: boolean
  preview?: PreviewPlanChangeResponse
  applyMode: PlanChangeApplyMode
  componentChoices: Record<string, ComponentChoice>
  /** Prices set on the target's charges priced by one amount, by component; empty: list. */
  prices: Record<string, string>
}

export const changePlanAtom = atomWithReset<ChangePlanState>({
  subscriptionId: '',
  currentPlanVersionId: '',
  currentPlanName: '',
  currency: '',
  offerCurrency: undefined,
  targetCurrency: undefined,
  currentOption: undefined,
  targetPlanVersionId: undefined,
  targetPlanName: undefined,
  option: undefined,
  optionPicked: false,
  preview: undefined,
  applyMode: PlanChangeApplyMode.END_OF_PERIOD,
  componentChoices: {},
  prices: {},
})
