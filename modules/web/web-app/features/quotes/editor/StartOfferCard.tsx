import { skipToken } from '@connectrpc/connect-query'
import { useMemo } from 'react'
import { useFormContext, useWatch } from 'react-hook-form'

import { slotItems } from '@/edition'
import { useGrantNames } from '@/features/offers/GrantChips'
import { grantsFromProto } from '@/features/offers/grants'
import { offerSummary } from '@/features/offers/offers'
import { useTrialPlans } from '@/features/plans/trial/TrialTermsFields'
import { THIS_PLAN } from '@/features/plans/trial/trialTerms'
import { AddTrialMenu, TrialCard, daysLabel, trialFrom } from '@/features/pricing/lines/TrialCard'
import { useQuery } from '@/lib/connectrpc'
import { getOffer, getPlanStartOffer } from '@/rpc/api/offers/v1/offers-OffersService_connectquery'
import { TrialAtEnd_Kind } from '@/rpc/api/plans/v1/models_pb'

import type { DiscountChoices } from '@/features/pricing/lines/DiscountMenu'
import type { BaseTrial, TrialDraft, TrialOfferChoice } from '@/features/pricing/lines/TrialCard'
import type { QuoteFormValues } from '@/features/quotes/editor/quoteFormSchema'
import type { TrialTerms } from '@/rpc/api/plans/v1/models_pb'

const noCatalogOffers = (): DiscountChoices['offers'] => []

const atEndOf = (terms: TrialTerms) =>
  terms.atEnd?.kind === TrialAtEnd_Kind.MANUAL ? ('manual' as const) : ('convert' as const)

/**
 * What the quoted subscription starts with, as a new subscription's: its free trial in one line,
 * with its offer when the offer gives it ("+ Free trial" while there is none: the offers with a
 * trial, or its own); an offer without a trial as a discount row of the first phase; and the
 * offers that can take its place. The same fields as before: the offer, and the trial the quote
 * carries.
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
  const trialDays = Number(days) > 0 ? Number(days) : 0
  const planGrants = planOffer?.grants ?? []
  // The offer gives the trial: one line for both, not a discount row of its own.
  const chosenOffer = catalogOffer ?? (offerMode === 'plan' ? planOffer : undefined)
  const offerSource = catalogOffer
    ? `Catalog offer${planOffer ? `, in place of the ${planName ?? ''} plan’s` : ''}`
    : `Start offer of the ${planName ?? ''} plan`
  const trialOffer =
    chosenOffer && offerTrial && trialDays
      ? {
          name: chosenOffer.name,
          gives:
            chosenOffer.grants.length > 0
              ? offerSummary({ grants: chosenOffer.grants }, grantNames)
              : undefined,
        }
      : undefined
  const base: BaseTrial | undefined = offerTrial
    ? {
        days: offerTrial.durationDays,
        featuresOf: offerTrial.trialPlanId || THIS_PLAN,
        source: trialOffer
          ? offerSource
          : catalogOffer
            ? `From the ${catalogOffer.name} offer`
            : planName
              ? `From the ${planName} plan`
              : 'From the plan',
      }
    : undefined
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

  const offer = trialOffer
    ? undefined
    : offerMode === 'plan' && planOffer && planGrants.length > 0
      ? {
          name: planOffer.name,
          meta: `Start offer of the ${planName ?? ''} plan · ${offerSummary({ grants: planGrants }, grantNames)}`,
        }
      : catalogOffer
        ? {
            name: catalogOffer.name,
            meta: `${offerSource} · ${offerSummary(catalogOffer, grantNames)}`,
          }
        : undefined

  const trialOf = (terms: TrialTerms) =>
    setTrial({
      days: terms.durationDays,
      featuresOf: terms.trialPlanId || undefined,
      atEnd: atEndOf(terms),
    })
  const catalogChoices = useCatalogChoices({
    planId,
    pickedId: offerMode === 'catalog' ? offerId : undefined,
    onPick: o => {
      setOffer('catalog', o.id)
      if (o.trial) trialOf(o.trial)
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

  // The offers a free trial can come from: the plan's, the catalog's with a trial.
  const trialSources: (TrialOfferChoice & { pick: () => void })[] = [
    ...(planOffer && planTrial
      ? [
          {
            key: 'plan',
            group: 'plan' as const,
            name: planOffer.name,
            detail: offerSummary({ trial: planTrial, grants: planGrants }, grantNames),
            pick: () => {
              setOffer('plan')
              trialOf(planTrial)
            },
          },
        ]
      : []),
    ...(catalogOffer?.trial
      ? [
          {
            key: catalogOffer.id,
            group: 'catalog' as const,
            name: catalogOffer.name,
            detail: offerSummary(catalogOffer, grantNames),
            pick: () => catalogOffer.trial && trialOf(catalogOffer.trial),
          },
        ]
      : []),
    ...catalogChoices.flatMap(c =>
      c.trial
        ? [
            {
              key: c.id,
              group: 'catalog' as const,
              name: c.name,
              detail: c.detail ?? '',
              pick: c.onPick,
            },
          ]
        : []
    ),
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
        offer={trialOffer}
        onRemove={
          trialOffer
            ? () => {
                setOffer('none')
                setTrial({})
              }
            : undefined
        }
      />
    ) : undefined,
    addTrialButton: trialDays ? undefined : (
      <AddTrialMenu
        planName={planName}
        subject="quote"
        offers={trialSources}
        onPick={key => trialSources.find(s => s.key === key)?.pick()}
        onCustom={() => setTrial({ days: 14 })}
      />
    ),
    /** The start offer, while it gives something besides its trial. */
    offer: offer && { ...offer, remove: () => setOffer('none') },
    offerChoices,
  }
}
