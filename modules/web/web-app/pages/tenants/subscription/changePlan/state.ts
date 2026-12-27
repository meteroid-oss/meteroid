import { atomWithReset } from 'jotai/utils'

import {
  BillingCycleChoice,
  DEFAULT_BILLING_CYCLE,
} from '@/pages/tenants/subscription/changePlan/BillingCycleField'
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
  /** The current option's name, set when its plan sells several. */
  currentOptionName?: string
  targetPlanVersionId?: string
  targetPlanName?: string
  /** The target option's name, set when its plan sells several. */
  targetOptionName?: string
  /** The alias of the target version's option bought; unset when it has none. */
  option?: string
  /** `option` was picked by hand for the target: the server's choice no longer replaces it. */
  optionPicked: boolean
  preview?: PreviewPlanChangeResponse
  applyMode: PlanChangeApplyMode
  /** What an immediate change asks of the billing cycle. */
  billingCycle: BillingCycleChoice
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
  currentOptionName: undefined,
  targetPlanVersionId: undefined,
  targetPlanName: undefined,
  targetOptionName: undefined,
  option: undefined,
  optionPicked: false,
  preview: undefined,
  applyMode: PlanChangeApplyMode.END_OF_PERIOD,
  billingCycle: DEFAULT_BILLING_CYCLE,
  componentChoices: {},
  prices: {},
})

/** A plan's name, with its option's when the plan sells several: "Team · Annual". */
export const planLabel = (name: string | undefined, optionName?: string) =>
  optionName ? `${name} · ${optionName}` : (name ?? '')
