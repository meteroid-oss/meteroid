import { skipToken } from '@connectrpc/connect-query'
import { Button, Label } from '@md/ui'
import { cn } from '@ui/lib'
import { useAtom } from 'jotai'
import { useEffect, useRef, useState } from 'react'
import { useSearchParams } from 'react-router'
import { useWizard } from 'react-use-wizard'

import { PageSection } from '@/components/layouts/shared/PageSection'
import { LADDER_PAGE_SIZE } from '@/features/plans/ladder/useAddToPricingPage'
import { OptionSelect } from '@/features/subscriptions/pricecomponents/OptionSelect'
import {
  byPosition,
  findOption,
  optionHandle,
} from '@/features/subscriptions/pricecomponents/planOption'
import { useQuery } from '@/lib/connectrpc'
import { changePlanAtom } from '@/pages/tenants/subscription/changePlan/state'
import { PlanStatus, PlanType } from '@/rpc/api/plans/v1/models_pb'
import { listPlans } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'
import { getPlanChangeOption } from '@/rpc/api/subscriptions/v1/subscriptions-SubscriptionsService_connectquery'
import {
  GetPlanChangeOptionResponse_Reason as Reason,
  PlanChangeApplyMode,
} from '@/rpc/api/subscriptions/v1/subscriptions_pb'

import type { PlanOverview } from '@/rpc/api/plans/v1/models_pb'

/** The options of `plan` sold in `currency`: a subscription never changes currency. */
const soldOptionsOf = (plan: PlanOverview, currency: string) =>
  byPosition(plan.options).filter(o =>
    plan.pricedOptions.some(p => p.optionId === o.id && p.currency === currency)
  )

/** Until the server answers: its own option when sold in its currency, else the first sold. */
const defaultOptionOf = (plan: PlanOverview, currency: string, current?: string) => {
  const sold = soldOptionsOf(plan, currency)
  const option = findOption(sold, current) ?? sold[0]
  return option && optionHandle(option)
}

const reasonLabel = (reason: Reason, currency: string) => {
  switch (reason) {
    case Reason.KEPT:
      return 'Same as now'
    case Reason.SAME_PERIOD:
      return 'Same billing period'
    case Reason.FIRST:
      return `First sold in ${currency}`
  }
}

export const StepSelectPlan = () => {
  const { nextStep } = useWizard()
  const [state, setState] = useAtom(changePlanAtom)
  const [selectedVersionId, setSelectedVersionId] = useState<string | undefined>(
    state.targetPlanVersionId
  )
  const choiceQuery = useQuery(
    getPlanChangeOption,
    selectedVersionId && state.subscriptionId
      ? { subscriptionId: state.subscriptionId, newPlanVersionId: selectedVersionId }
      : skipToken
  )
  const choice = choiceQuery.data
  useEffect(() => {
    if (state.optionPicked || !choice?.alias || choice.alias === state.option) return
    setState(prev => ({ ...prev, option: choice.alias, preview: undefined, componentChoices: {} }))
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [choice, state.optionPicked])

  const plansQuery = useQuery(listPlans, {
    filters: {
      types: [PlanType.STANDARD, PlanType.FREE],
      statuses: [PlanStatus.ACTIVE],
      currency: state.currency || undefined,
    },
    pagination: { page: 0, perPage: LADDER_PAGE_SIZE },
  })

  const plans = plansQuery.data?.plans ?? []

  const eligiblePlans = plans.filter(plan => {
    if (!plan.activeVersion) return false
    if (plan.activeVersion.id === state.currentPlanVersionId) return false
    return true
  })

  const handleSelect = (plan: PlanOverview) => {
    const versionId = plan.activeVersion!.id
    setSelectedVersionId(versionId)
    setState(prev => ({
      ...prev,
      targetPlanVersionId: versionId,
      targetPlanName: plan.name,
      option: defaultOptionOf(plan, prev.currency, prev.currentOption),
      optionPicked: false,
      preview: undefined,
      componentChoices: {},
      // A new target may forbid an immediate change: its preview starts at the period's end.
      applyMode: PlanChangeApplyMode.END_OF_PERIOD,
    }))
  }

  // `?targetPlanVersionId=` (e.g. from a signal's option) preselects the target and moves on.
  const [params] = useSearchParams()
  const preset = params.get('targetPlanVersionId')
  const presetApplied = useRef(false)
  useEffect(() => {
    if (!preset || presetApplied.current || !state.currentPlanVersionId) return
    const target = eligiblePlans.find(plan => plan.activeVersion?.id === preset)
    if (!target) return
    presetApplied.current = true
    handleSelect(target)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [preset, state.currentPlanVersionId, eligiblePlans.length])
  // A preset moves on once the server's option for it is set (or could not be read).
  const presetDone = useRef(false)
  useEffect(() => {
    if (!presetApplied.current || presetDone.current || choiceQuery.isPending) return
    if (choice?.alias && choice.alias !== state.option) return
    presetDone.current = true
    nextStep()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [choiceQuery.isPending, choice, state.option])

  const selectedPlan = eligiblePlans.find(plan => plan.activeVersion?.id === selectedVersionId)
  // The added components' prices and cadence are this option's: their choices start over.
  const chooseOption = (handle: string) =>
    setState(prev => ({
      ...prev,
      option: handle,
      optionPicked: true,
      preview: undefined,
      componentChoices: {},
    }))
  const soldOptions = selectedPlan ? soldOptionsOf(selectedPlan, state.currency) : []
  const shownOption = findOption(soldOptions, state.option)

  const handleNext = () => {
    if (selectedVersionId) {
      nextStep()
    }
  }

  return (
    <div className="space-y-6">
      <PageSection
        header={{
          title: 'Select Target Plan',
          subtitle: `Current plan: ${state.currentPlanName}`,
        }}
      >
        {plansQuery.isLoading ? (
          <div className="text-sm text-muted-foreground">Loading plans...</div>
        ) : eligiblePlans.length === 0 ? (
          <div className="text-sm text-muted-foreground">
            No eligible plans available for plan change.
          </div>
        ) : (
          <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
            {eligiblePlans.map(plan => (
              <div
                key={plan.activeVersion!.id}
                onClick={() => handleSelect(plan)}
                className={cn(
                  'cursor-pointer rounded-lg border p-4 transition-colors',
                  selectedVersionId === plan.activeVersion!.id
                    ? 'border-brand bg-brand/5'
                    : 'border-border hover:border-brand/50'
                )}
              >
                <div className="font-medium text-foreground">{plan.name}</div>
                <div className="text-sm text-muted-foreground">
                  Version {plan.activeVersion!.version}
                </div>
                {plan.description && (
                  <div className="text-sm text-muted-foreground mt-1">{plan.description}</div>
                )}
              </div>
            ))}
          </div>
        )}
        {soldOptions.length > 1 && (
          <div className="mt-4 flex max-w-lg items-center gap-3">
            <Label className="text-sm text-muted-foreground">Option</Label>
            <OptionSelect
              options={soldOptions}
              value={shownOption}
              onChange={chooseOption}
              className="w-64"
            />
            {choice && shownOption && choice.alias === shownOption.alias && (
              <span className="text-xs text-muted-foreground">
                {reasonLabel(choice.reason, state.currency)}
              </span>
            )}
          </div>
        )}
      </PageSection>

      <div className="flex gap-2 justify-end">
        <Button variant="primary" onClick={handleNext} disabled={!selectedVersionId}>
          Next
        </Button>
      </div>
    </div>
  )
}
