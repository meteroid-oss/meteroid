import { ladderOf } from '@/features/plans/ladder/ladderOrder'
import { PlanOverview, PlanStatus } from '@/rpc/api/plans/v1/models_pb'

/** A value a pricing page switch can offer, and the plans on offer selling it. */
export interface SwitchChoice {
  value: string
  label: string
  plans: string[]
}

/**
 * What the live plans on offer sell, as the server checks a switch: each shown option by alias
 * (named as the first plan selling it names it), and each currency, in ladder order.
 */
export const switchChoices = (
  plans: PlanOverview[]
): { options: SwitchChoice[]; currencies: SwitchChoice[] } => {
  const options = new Map<string, SwitchChoice>()
  const currencies = new Map<string, SwitchChoice>()
  const add = (into: Map<string, SwitchChoice>, value: string, label: string, plan: string) => {
    const choice = into.get(value) ?? { value, label, plans: [] }
    if (!choice.plans.includes(plan)) choice.plans.push(plan)
    into.set(value, choice)
  }
  for (const plan of ladderOf(plans).filter(plan => plan.planStatus === PlanStatus.ACTIVE)) {
    for (const priced of plan.pricedOptions) {
      const option = plan.options.find(option => option.id === priced.optionId)
      if (!option || option.hidden) continue
      add(options, option.alias, option.name, plan.name)
      add(currencies, priced.currency, priced.currency, plan.name)
    }
  }
  return { options: [...options.values()], currencies: [...currencies.values()] }
}
