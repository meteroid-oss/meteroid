import { skipToken } from '@connectrpc/connect-query'
import { useMemo } from 'react'

import { useGrantNames } from '@/features/offers/GrantChips'
import { grantsFromProto } from '@/features/offers/grants'
import { usePlanWithVersion } from '@/features/plans/hooks/usePlan'
import { useTrialPlans } from '@/features/plans/trial/TrialTermsFields'
import { toTrialForm, trialChips } from '@/features/plans/trial/trialTerms'
import { useQuery } from '@/lib/connectrpc'
import { getPlanStartOffer } from '@/rpc/api/offers/v1/offers-OffersService_connectquery'
import { PlanType } from '@/rpc/api/plans/v1/models_pb'

/**
 * What every new subscription to the plan starts with: its trial, in a few words ("14 days",
 * "Card required", …), and the start offer's grants.
 */
export const usePlanStart = () => {
  const { plan, trial } = usePlanWithVersion()
  const startOffer = useQuery(getPlanStartOffer, plan ? { planId: plan.id } : skipToken).data
    ?.startOffer
  const { planName, optionName } = useTrialPlans(plan?.id)
  const grants = useMemo(() => grantsFromProto(startOffer?.offer?.grants ?? []), [startOffer])
  const grantNames = useGrantNames(grants)
  const terms = startOffer ? startOffer.offer?.trial : trial?.terms
  const isFreePlan = plan?.planType === PlanType.FREE
  const trialLabels = terms
    ? trialChips(toTrialForm(terms), {
        isFreePlan,
        planName,
        optionName,
        ownName: plan?.name,
      }).map(chip => chip.label)
    : []
  return { startOffer, trial: terms, trialLabels, isFreePlan, grants, grantNames }
}
