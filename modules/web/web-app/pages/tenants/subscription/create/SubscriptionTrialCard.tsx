import { skipToken } from '@connectrpc/connect-query'
import { addDays, differenceInCalendarDays, format } from 'date-fns'
import { useAtom } from 'jotai'
import { useEffect } from 'react'

import { useTrialPlans } from '@/features/plans/trial/TrialTermsFields'
import { THIS_PLAN } from '@/features/plans/trial/trialTerms'
import { AddTrialButton, TrialCard, daysLabel } from '@/features/pricing/lines/TrialCard'
import { useQuery } from '@/lib/connectrpc'
import { createSubscriptionAtom } from '@/pages/tenants/subscription/create/state'
import { getOffer } from '@/rpc/api/offers/v1/offers-OffersService_connectquery'
import { ActivationCondition } from '@/rpc/api/subscriptions/v1/models_pb'

import type { BaseTrial, TrialDraft } from '@/features/pricing/lines/TrialCard'
import type { TrialTerms } from '@/rpc/api/plans/v1/models_pb'

/**
 * The new subscription's free trial, before its first phase: the chosen start offer's (the plan's,
 * unless a catalog offer takes its place), none, or one of its own. Its line, and "+ Free trial"
 * for the section's title while there is none.
 */
export const useSubscriptionTrial = ({
  planId,
  planName,
  planTrial,
  planLoaded,
}: {
  planId?: string
  planName?: string
  /** The plan's trial, when it has one. */
  planTrial?: TrialTerms
  planLoaded: boolean
}) => {
  const [state, setState] = useAtom(createSubscriptionAtom)
  const { featurePlans } = useTrialPlans(planId)
  const catalog = state.startOfferMode === 'catalog'
  const catalogOffer = useQuery(
    getOffer,
    catalog && state.startOfferId ? { id: state.startOfferId } : skipToken
  ).data?.offer
  // "The plan's" is the chosen offer's trial: the plan's own, a catalog offer's, none without one.
  const offerTrial = catalog
    ? catalogOffer?.trial
    : state.startOfferMode === 'plan'
      ? planTrial
      : undefined

  // A plan without a trial has none to give.
  useEffect(() => {
    if (planLoaded && !planTrial && !catalog) {
      setState(prev => (prev.trialMode === 'plan' ? { ...prev, trialMode: 'none' } : prev))
    }
  }, [planLoaded, planTrial, catalog, setState])

  const base: BaseTrial | undefined = offerTrial
    ? {
        days: offerTrial.durationDays,
        featuresOf: offerTrial.trialPlanId ?? THIS_PLAN,
        source: catalog
          ? `From the ${catalogOffer?.name ?? 'chosen'} offer`
          : planName
            ? `From the ${planName} plan`
            : 'From the plan',
      }
    : undefined

  const value: TrialDraft = {
    mode: state.trialMode,
    days: state.trialDuration,
    until: state.trialUntil,
    featuresOf: state.trialFeaturesOf ?? planTrial?.trialPlanId ?? THIS_PLAN,
  }

  const onChange = (draft: TrialDraft) =>
    setState(prev => ({
      ...prev,
      trialMode: draft.mode === 'plan' && !offerTrial ? 'none' : draft.mode,
      trialDuration: draft.mode === 'custom' && !draft.until ? draft.days : undefined,
      trialUntil: draft.mode === 'custom' ? draft.until : undefined,
      trialFeaturesOf: draft.mode === 'custom' ? draft.featuresOf : undefined,
    }))

  // Its days: the offer's, its own, or up to its end date.
  const days =
    state.trialMode === 'plan'
      ? (offerTrial?.durationDays ?? 0)
      : state.trialMode === 'custom'
        ? state.trialUntil
          ? Math.max(1, differenceInCalendarDays(state.trialUntil, state.startDate))
          : (state.trialDuration ?? 0)
        : 0
  const hasTrial = state.trialMode !== 'none' && days > 0
  const length =
    state.trialMode === 'custom' && state.trialUntil
      ? `until ${format(state.trialUntil, 'MMM d')}`
      : daysLabel(days)
  // Billing starts after it: on a day once the start is a date, else so many days in.
  const onDate = state.activationCondition === ActivationCondition.ON_START
  const billingStarts = onDate ? format(addDays(state.startDate, days), 'MMM d') : `after ${length}`

  return {
    hasTrial,
    days,
    card: hasTrial ? (
      <TrialCard
        value={value}
        onChange={onChange}
        base={base}
        length={length}
        days={days}
        featurePlans={featurePlans}
        planName={planName}
        subject="subscription"
        billingStarts={billingStarts}
      />
    ) : undefined,
    addButton: hasTrial ? undefined : <AddTrialButton base={base} onChange={onChange} />,
  }
}
