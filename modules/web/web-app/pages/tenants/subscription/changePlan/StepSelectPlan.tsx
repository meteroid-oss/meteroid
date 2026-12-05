import { skipToken } from '@connectrpc/connect-query'
import { Badge, Button, Input, Label } from '@md/ui'
import { cn } from '@ui/lib'
import { useAtom } from 'jotai'
import { useEffect, useRef, useState } from 'react'
import { useSearchParams } from 'react-router'
import { useWizard } from 'react-use-wizard'

import { PageSection } from '@/components/layouts/shared/PageSection'
import { LADDER_PAGE_SIZE } from '@/features/plans/ladder/useAddToPricingPage'
import { muted, readPrice } from '@/features/plans/storefront/priceReading'
import { soldOptionsOf, targetCurrencyOf } from '@/features/subscriptions/planChange/changeCurrency'
import { OptionSelect } from '@/features/subscriptions/pricecomponents/OptionSelect'
import { findOption, optionHandle } from '@/features/subscriptions/pricecomponents/planOption'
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

/** Until the server answers: its own option when sold in its currency, else the first sold. */
const defaultOptionOf = (plan: PlanOverview, currency: string | undefined, current?: string) => {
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
    case Reason.NAMED:
      return undefined
  }
}

export const StepSelectPlan = () => {
  const { nextStep } = useWizard()
  const [state, setState] = useAtom(changePlanAtom)
  const [selectedVersionId, setSelectedVersionId] = useState<string | undefined>(
    state.targetPlanVersionId
  )
  // A provisional subscription's change may be priced in another currency, per option (ADR-0028).
  const choiceQuery = useQuery(
    getPlanChangeOption,
    selectedVersionId && state.subscriptionId
      ? {
          subscriptionId: state.subscriptionId,
          newPlanVersionId: selectedVersionId,
          option: state.optionPicked ? state.option : undefined,
        }
      : skipToken
  )
  const choice = choiceQuery.data
  useEffect(() => {
    if (!choice) return
    const targetCurrency = choice.currency || undefined
    const option =
      !state.optionPicked && choice.alias && choice.alias !== state.option
        ? choice.alias
        : state.option
    if (targetCurrency === state.targetCurrency && option === state.option) return
    setState(prev => ({
      ...prev,
      targetCurrency,
      option,
      preview: undefined,
      componentChoices: {},
    }))
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [choice, state.optionPicked])

  const plansQuery = useQuery(listPlans, {
    filters: {
      types: [PlanType.STANDARD, PlanType.FREE],
      statuses: [PlanStatus.ACTIVE],
      currency: state.offerCurrency || undefined,
    },
    pagination: { page: 0, perPage: LADDER_PAGE_SIZE },
  })

  const plans = plansQuery.data?.plans ?? []

  const eligiblePlans = plans.filter(plan => {
    if (!plan.activeVersion) return false
    if (plan.activeVersion.id === state.currentPlanVersionId) return false
    return true
  })
  const currentPlan = plans.find(plan => plan.activeVersion?.id === state.currentPlanVersionId)
  const [search, setSearch] = useState('')
  const shownPlans = [...(currentPlan ? [currentPlan] : []), ...eligiblePlans].filter(plan =>
    plan.name.toLowerCase().includes(search.trim().toLowerCase())
  )

  const handleSelect = (plan: PlanOverview) => {
    const versionId = plan.activeVersion!.id
    setSelectedVersionId(versionId)
    setState(prev => ({
      ...prev,
      targetPlanVersionId: versionId,
      targetPlanName: plan.name,
      option: defaultOptionOf(plan, prev.offerCurrency, prev.currentOption),
      optionPicked: false,
      targetCurrency: undefined,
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
    if (choice && (choice.currency || undefined) !== state.targetCurrency) return
    presetDone.current = true
    nextStep()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [choiceQuery.isPending, choice, state.option, state.targetCurrency])

  const selectedPlan = eligiblePlans.find(plan => plan.activeVersion?.id === selectedVersionId)
  // The added components' prices and cadence are this option's: their choices start over.
  const chooseOption = (handle: string) =>
    setState(prev => ({
      ...prev,
      option: handle,
      optionPicked: true,
      targetCurrency: undefined,
      preview: undefined,
      componentChoices: {},
    }))
  const soldOptions = selectedPlan ? soldOptionsOf(selectedPlan, state.offerCurrency) : []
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
          title: 'Select target plan',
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
          <>
            <Input
              placeholder="Search plans"
              value={search}
              onChange={e => setSearch(e.target.value)}
              className="mb-4 max-w-xs"
            />
            {shownPlans.length === 0 && (
              <div className="text-sm text-muted-foreground">No plans match your search.</div>
            )}
            <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
              {shownPlans.map(plan => {
                const isCurrent = plan === currentPlan
                const selected = selectedVersionId === plan.activeVersion!.id
                const reading = readPrice(
                  plan,
                  undefined,
                  state.currency,
                  selected ? state.option : state.currentOption
                )
                return (
                  <div
                    key={plan.activeVersion!.id}
                    onClick={isCurrent ? undefined : () => handleSelect(plan)}
                    aria-disabled={isCurrent || undefined}
                    className={cn(
                      'rounded-lg border p-4 transition-colors',
                      isCurrent
                        ? 'cursor-default border-border opacity-60'
                        : selected
                          ? 'cursor-pointer border-brand bg-brand/5'
                          : 'cursor-pointer border-border hover:border-brand/50'
                    )}
                  >
                    <div className="flex items-center gap-2">
                      <span className="font-medium text-foreground">{plan.name}</span>
                      {isCurrent && <Badge variant="secondary">Current</Badge>}
                    </div>
                    <div className="mt-1 text-sm">
                      {reading.headline}
                      {reading.extras.length > 0 && muted(` ${reading.extras.join(' · ')}`)}
                    </div>
                    <div className="text-sm text-muted-foreground">
                      Version {plan.activeVersion!.version}
                    </div>
                    {plan.description && (
                      <div className="text-sm text-muted-foreground mt-1">{plan.description}</div>
                    )}
                  </div>
                )
              })}
            </div>
          </>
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
                {reasonLabel(choice.reason, targetCurrencyOf(state))}
              </span>
            )}
          </div>
        )}
      </PageSection>

      <div className="flex gap-2 justify-end">
        <Button
          variant="primary"
          onClick={handleNext}
          disabled={!selectedVersionId || choiceQuery.isPending}
        >
          Next
        </Button>
      </div>
    </div>
  )
}
