import { skipToken } from '@connectrpc/connect-query'
import { useMemo } from 'react'
import { useFormContext, useWatch } from 'react-hook-form'

import { slotItems } from '@/edition'
import { useGrantNames } from '@/features/offers/GrantChips'
import { grantsFromProto } from '@/features/offers/grants'
import { offerSummary } from '@/features/offers/offers'
import { useTrialPlans } from '@/features/plans/trial/TrialTermsFields'
import { THIS_PLAN } from '@/features/plans/trial/trialTerms'
import { AddTrialButton, TrialCard, daysLabel, trialFrom } from '@/features/pricing/lines/TrialCard'
import { useQuery } from '@/lib/connectrpc'
import { getOffer, getPlanStartOffer } from '@/rpc/api/offers/v1/offers-OffersService_connectquery'
import { TrialAtEnd_Kind } from '@/rpc/api/plans/v1/models_pb'

import type { DiscountChoices } from '@/features/pricing/lines/DiscountMenu'
import type { BaseTrial, TrialDraft } from '@/features/pricing/lines/TrialCard'
import type { QuoteFormValues } from '@/features/quotes/editor/quoteFormSchema'
import type { TrialTerms } from '@/rpc/api/plans/v1/models_pb'

const noCatalogOffers = (): DiscountChoices['offers'] => []

const atEndOf = (terms: TrialTerms) =>
  terms.atEnd?.kind === TrialAtEnd_Kind.MANUAL ? ('manual' as const) : ('convert' as const)

/**
 * What the quoted subscription starts with, as a new subscription's: its free trial in one line
 * (and "+ Free trial" while there is none), its start offer as a discount row of the first phase
 * (the plan's, or one from the catalog in its place) and the offers that can take its place. The
 * same fields as before: the offer, and the trial the quote carries.
 */
export const useQuoteStart = ({
  planId,
  planName,
  planTrial,
}: {
  planId?: string
  planName?: string
  /** The plan's trial, copied with its offer. */
  planTrial?: TrialTerms
}) => {
  const { control, setValue } = useFormContext<QuoteFormValues>()
  const [offerMode = 'plan', offerId, days, featuresOf, atEnd] = useWatch({
    control,
    name: ['offer', 'offer_id', 'trial_duration', 'trial_plan_id', 'trial_end_action'],
  })
  const planOffer = useQuery(getPlanStartOffer, planId ? { planId } : skipToken).data?.startOffer
    ?.offer
  const catalogOffer = useQuery(
    getOffer,
    offerMode === 'catalog' && offerId ? { id: offerId } : skipToken
  ).data?.offer
  const grantNames = useGrantNames(
    useMemo(
      () => [
        ...grantsFromProto(planOffer?.grants ?? []),
        ...grantsFromProto(catalogOffer?.grants ?? []),
      ],
      [planOffer, catalogOffer]
    )
  )
  const { featurePlans } = useTrialPlans(planId)
  // The edition's catalog offers, in the discount menu after the plan's; none without one.
  const useCatalogChoices = slotItems('quoteCreate.offer')[0]?.useChoices ?? noCatalogOffers

  const options = { shouldDirty: true, shouldValidate: true }
  const setTrial = (next: { days?: number; featuresOf?: string; atEnd?: 'convert' | 'manual' }) => {
    setValue('trial_duration', next.days, options)
    setValue('trial_plan_id', next.featuresOf, options)
    setValue('trial_end_action', next.atEnd ?? 'convert', options)
  }

  // The trial the offer carries: the plan's, the catalog offer's; none without one.
  const offerTrial = catalogOffer
    ? catalogOffer.trial
    : offerMode === 'plan'
      ? planTrial
      : undefined
  const base: BaseTrial | undefined = offerTrial
    ? {
        days: offerTrial.durationDays,
        featuresOf: offerTrial.trialPlanId || THIS_PLAN,
        source: catalogOffer
          ? `From the ${catalogOffer.name} offer`
          : planName
            ? `From the ${planName} plan`
            : 'From the plan',
      }
    : undefined
  const trialDays = Number(days) > 0 ? Number(days) : 0
  const own = {
    days: trialDays,
    featuresOf: featuresOf || THIS_PLAN,
    atEnd: (atEnd ?? 'convert') as 'convert' | 'manual',
  }
  const value: TrialDraft = !trialDays
    ? { mode: 'none' }
    : trialFrom(base, own).mode === 'plan'
      ? { mode: 'plan' }
      : { mode: 'custom', ...own }
  const onChange = (next: TrialDraft) => {
    if (next.mode === 'none') setTrial({})
    else if (next.mode === 'plan' && offerTrial)
      setTrial({
        days: offerTrial.durationDays,
        featuresOf: offerTrial.trialPlanId || undefined,
        atEnd: atEndOf(offerTrial),
      })
    else
      setTrial({
        days: next.days ?? 14,
        featuresOf: next.featuresOf === THIS_PLAN ? undefined : next.featuresOf,
        atEnd: next.atEnd,
      })
  }

  const setOffer = (mode: QuoteFormValues['offer'], id?: string) => {
    setValue('offer', mode, { shouldDirty: true })
    setValue('offer_id', mode === 'catalog' ? id : undefined, options)
  }
  const planGrants = planOffer?.grants ?? []

  const offer =
    offerMode === 'plan' && planOffer && planGrants.length > 0
      ? {
          name: planOffer.name,
          meta: `Start offer of the ${planName ?? ''} plan · ${offerSummary({ grants: planGrants }, grantNames)}`,
        }
      : catalogOffer
        ? {
            name: catalogOffer.name,
            meta: `Catalog offer${planOffer ? `, in place of the ${planName ?? ''} plan’s` : ''} · ${offerSummary(catalogOffer, grantNames)}`,
          }
        : undefined

  const catalogChoices = useCatalogChoices({
    planId,
    pickedId: offerMode === 'catalog' ? offerId : undefined,
    onPick: o => {
      setOffer('catalog', o.id)
      if (o.trial)
        setTrial({
          days: o.trial.durationDays,
          featuresOf: o.trial.trialPlanId || undefined,
          atEnd: atEndOf(o.trial),
        })
    },
  })
  const offerChoices: DiscountChoices['offers'] = [
    ...(planOffer && planGrants.length > 0 && offerMode !== 'plan'
      ? [
          {
            id: 'plan',
            name: planOffer.name,
            detail: `${offerSummary({ grants: planGrants }, grantNames)} · ${planName} plan`,
            onPick: () => setOffer('plan'),
          },
        ]
      : []),
    ...catalogChoices,
  ]

  return {
    trialCard: trialDays ? (
      <TrialCard
        value={value}
        onChange={onChange}
        base={base}
        length={daysLabel(trialDays)}
        days={trialDays}
        featurePlans={featurePlans}
        planName={planName}
        subject="quote"
        allowAtEnd
        billingStarts={`after ${daysLabel(trialDays)}`}
      />
    ) : undefined,
    addTrialButton: trialDays ? undefined : <AddTrialButton base={base} onChange={onChange} />,
    /** The start offer, while it gives something besides its trial. */
    offer: offer && { ...offer, remove: () => setOffer('none') },
    offerChoices,
  }
}
