import { skipToken } from '@connectrpc/connect-query'
import { addDays, differenceInCalendarDays, format } from 'date-fns'
import { useAtom } from 'jotai'
import { useEffect, useState } from 'react'

import { useTrialPlans } from '@/features/plans/trial/TrialTermsFields'
import { THIS_PLAN } from '@/features/plans/trial/trialTerms'
import { AddTrialMenu, TrialCard, daysLabel } from '@/features/pricing/lines/TrialCard'
import { useQuery } from '@/lib/connectrpc'
import { createSubscriptionAtom } from '@/pages/tenants/subscription/create/state'
import { getOffer } from '@/rpc/api/offers/v1/offers-OffersService_connectquery'
import { ActivationCondition } from '@/rpc/api/subscriptions/v1/models_pb'

import { SubscriptionTrialEditor } from './SubscriptionTrialEditor'
import {
  chosenOfferTrial,
  ownTrialChoice,
  pickStartOffer,
  sourceTrial,
  trialEndNote,
  trialEndOf,
} from './trial'

import type { OwnTrial, TrialSource } from './trial'
import type { BaseTrial, TrialDraft } from '@/features/pricing/lines/TrialCard'
import type { TrialTerms } from '@/rpc/api/plans/v1/models_pb'

/** A source as the start offer it is. */
const offerOf = (key: string) =>
  key === 'plan' ? ({ mode: 'plan' } as const) : ({ mode: 'catalog', id: key } as const)

/**
 * The new subscription's free trial, before its first phase: the chosen start offer's (the plan's,
 * unless a catalog offer takes its place), none, or one of its own. One line with its offer, when
 * it comes with one; "+ Free trial" for the section's title while there is none.
 */
export const useSubscriptionTrial = ({
  planId,
  planName,
  planTrial,
  planLoaded,
  isFreePlan,
  withheld = false,
  sources = [],
  offer,
  onRemoveOffer,
}: {
  planId?: string
  planName?: string
  /** The plan's trial, when it has one (a free plan's: its reverse trial). */
  planTrial?: TrialTerms
  planLoaded: boolean
  isFreePlan: boolean
  /** The plan's start offer is left out: the customer already had it, and its trial. */
  withheld?: boolean
  /** The offers with a trial it can come from, the one chosen included. */
  sources?: TrialSource[]
  /** The chosen start offer, when it gives a trial: one line with it. */
  offer?: { name: string; gives?: string; source: string }
  /** Takes the chosen offer off: its trial and all else it gives. */
  onRemoveOffer?: () => void
}) => {
  const [state, setState] = useAtom(createSubscriptionAtom)
  const [editing, setEditing] = useState(false)
  const { featurePlans, planName: namePlan, optionName } = useTrialPlans(planId)
  const catalog = state.startOfferMode === 'catalog'
  const catalogOffer = useQuery(
    getOffer,
    catalog && state.startOfferId ? { id: state.startOfferId } : skipToken
  ).data?.offer
  // "The plan's" is the chosen offer's trial: the plan's own, a catalog offer's, none without one.
  const offerTrial = chosenOfferTrial({
    startOfferMode: state.startOfferMode,
    planTrial,
    catalogTrial: catalogOffer?.trial,
    withheld,
  })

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
        source: offer
          ? offer.source
          : catalog
            ? `From the ${catalogOffer?.name ?? 'chosen'} offer`
            : planName
              ? `From the ${planName} plan`
              : 'From the plan',
      }
    : undefined
  const baseEnd = trialEndOf(offerTrial)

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
      trialEnd: undefined,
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

  const custom = state.trialMode === 'custom'
  const end = custom ? (state.trialEnd ?? baseEnd) : baseEnd
  const own: OwnTrial = {
    days,
    until: custom ? state.trialUntil : undefined,
    featuresOf: custom ? (state.trialFeaturesOf ?? THIS_PLAN) : (base?.featuresOf ?? THIS_PLAN),
    end,
  }
  // Where it comes from: the chosen offer, or its own.
  const current = offer ? (catalog ? (state.startOfferId ?? 'custom') : 'plan') : 'custom'
  const apply = (next: OwnTrial, key: string) => {
    const source = sources.find(s => s.key === key)
    setState(prev => ({
      ...prev,
      // Its own in place of an offer's: the offer goes, with all it gives.
      ...(key === current
        ? {}
        : key === 'custom'
          ? { startOfferMode: 'none' as const, startOfferId: undefined }
          : pickStartOffer(offerOf(key), false)),
      ...ownTrialChoice(next, source ? sourceTrial(source) : undefined),
    }))
    setEditing(false)
  }

  return {
    hasTrial,
    days,
    card: hasTrial ? (
      <>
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
          onEdit={() => setEditing(true)}
          note={isFreePlan ? undefined : trialEndNote(end, namePlan, optionName)}
          offer={offer && { name: offer.name, gives: offer.gives }}
          onRemove={offer ? onRemoveOffer : undefined}
        />
        {editing && (
          <SubscriptionTrialEditor
            value={own}
            isFreePlan={isFreePlan}
            planId={planId}
            startDate={onDate ? state.startDate : undefined}
            canReset={!!base && custom}
            sources={sources}
            source={current}
            planName={planName}
            onApply={apply}
            onReset={() => {
              onChange({ mode: 'plan' })
              setEditing(false)
            }}
            onClose={() => setEditing(false)}
          />
        )}
      </>
    ) : undefined,
    addButton: hasTrial ? undefined : (
      <AddTrialMenu
        planName={planName}
        offers={sources}
        onPick={key => setState(prev => ({ ...prev, ...pickStartOffer(offerOf(key), true) }))}
        onCustom={() => {
          onChange({ mode: 'custom', days: 14, featuresOf: THIS_PLAN })
          setEditing(true)
        }}
      />
    ),
  }
}
