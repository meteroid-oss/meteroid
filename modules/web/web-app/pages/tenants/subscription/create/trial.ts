import { differenceInCalendarDays } from 'date-fns'
import { z } from 'zod'

import {
  THIS_PLAN,
  checkTrialTerms,
  switchTargetLabel,
  toTrialForm,
  toTrialTerms,
  trialTermsShape,
} from '@/features/plans/trial/trialTerms'
import { mapDatev2 } from '@/lib/mapping'
import { rpcErrorMessage } from '@/lib/rpcError'

import type { OptionNamer, PlanNamer, TrialTermsForm } from '@/features/plans/trial/trialTerms'
import type { TrialTerms } from '@/rpc/api/plans/v1/models_pb'
import type { OfferRequestSchema, TrialRequestSchema } from '@/rpc/api/subscriptions/v1/models_pb'
import type { MessageInitShape } from '@bufbuild/protobuf'

/** The plan's start offer, none, or a catalog offer in its place. */
export type StartOfferMode = 'plan' | 'none' | 'catalog'

/** The chosen start offer's trial (`plan`), none, or one of its own. */
export type TrialMode = 'plan' | 'none' | 'custom'

/** What a trial ends with, as the plan editor sets it. */
export type TrialEnd = Pick<
  TrialTermsForm,
  | 'atEnd'
  | 'atEndPlanVersionId'
  | 'atEndOption'
  | 'withoutCard'
  | 'withoutCardPlanVersionId'
  | 'withoutCardOption'
>

export interface TrialChoice {
  startOfferMode?: StartOfferMode
  startOfferId?: string
  trialMode: TrialMode
  trialDuration?: number
  trialUntil?: Date
  /** THIS_PLAN, another plan's id, or unset for the plan's trial's. */
  trialFeaturesOf?: string
  /** A trial of its own's end; unset: the chosen offer's trial's. */
  trialEnd?: TrialEnd
}

/** A trial of its own as its editor sets it: days or an end date (exclusive), features, end. */
export interface OwnTrial {
  days: number
  until?: Date
  /** THIS_PLAN, or the plan whose features it gives. */
  featuresOf: string
  end: TrialEnd
}

const sameEnd = (a: TrialEnd, b: TrialEnd) =>
  a.atEnd === b.atEnd &&
  (a.atEnd !== 'switch' ||
    (a.atEndPlanVersionId === b.atEndPlanVersionId && a.atEndOption === b.atEndOption)) &&
  (a.atEnd !== 'convert' ||
    (a.withoutCard === b.withoutCard &&
      (a.withoutCard !== 'switch' ||
        (a.withoutCardPlanVersionId === b.withoutCardPlanVersionId &&
          a.withoutCardOption === b.withoutCardOption))))

/**
 * The creation's trial once its editor applies `next`: the start offer's again when it matches
 * it (`base`, its days, features and end), else one of its own, by days or until a date.
 */
export const ownTrialChoice = (
  next: OwnTrial,
  base?: Omit<OwnTrial, 'until'>
): Pick<
  TrialChoice,
  'trialMode' | 'trialDuration' | 'trialUntil' | 'trialFeaturesOf' | 'trialEnd'
> =>
  base &&
  !next.until &&
  next.days === base.days &&
  next.featuresOf === base.featuresOf &&
  sameEnd(next.end, base.end)
    ? {
        trialMode: 'plan',
        trialDuration: undefined,
        trialUntil: undefined,
        trialFeaturesOf: undefined,
        trialEnd: undefined,
      }
    : {
        trialMode: 'custom',
        trialDuration: next.until ? undefined : next.days,
        trialUntil: next.until,
        trialFeaturesOf: next.featuresOf,
        trialEnd: next.end,
      }

type TrialLength = Pick<TrialChoice, 'trialMode' | 'trialDuration' | 'trialUntil'>

/** The trial's days: the chosen offer's (`offerTrial`), its own, or up to its end from `start`. */
export const trialDaysOf = (choice: TrialLength, start: Date, offerTrial?: TrialTerms): number => {
  switch (choice.trialMode) {
    case 'plan':
      return offerTrial?.durationDays ?? 0
    case 'none':
      return 0
    case 'custom':
      return choice.trialUntil
        ? Math.max(1, differenceInCalendarDays(choice.trialUntil, start))
        : (choice.trialDuration ?? 0)
  }
}

/**
 * A trial of its own until a date, in the days it lasts from `start`: once the subscription starts
 * when paid or activated, a fixed end date would shorten or pass before it starts.
 */
export const trialInDays = <T extends TrialLength>(choice: T, start: Date): T =>
  choice.trialMode === 'custom' && choice.trialUntil
    ? { ...choice, trialDuration: trialDaysOf(choice, start), trialUntil: undefined }
    : choice

/** The editor's form: the trial terms, lasting days or until a date after `start`. */
export const ownTrialSchema = (start?: Date) =>
  z
    .object({
      ...trialTermsShape,
      // Checked below, only while the trial lasts days.
      days: z.unknown(),
      length: z.enum(['days', 'until']),
      until: z.date().optional(),
    })
    .superRefine((value, ctx) => {
      checkTrialTerms(value, ctx)
      if (value.length === 'days') {
        const days = trialTermsShape.days.safeParse(value.days)
        if (!days.success)
          ctx.addIssue({
            code: 'custom',
            message: days.error.issues[0]?.message ?? 'Enter a number of days',
            path: ['days'],
          })
      } else if (!value.until) {
        ctx.addIssue({ code: 'custom', message: 'Pick its end date', path: ['until'] })
      } else if (start && differenceInCalendarDays(value.until, start) < 1) {
        ctx.addIssue({ code: 'custom', message: 'After the start date', path: ['until'] })
      }
    })

export type OwnTrialForm = z.output<ReturnType<typeof ownTrialSchema>>

/** The end of `terms` (a plan's or an offer's trial), or convert and await payment. */
export const trialEndOf = (terms?: TrialTerms): TrialEnd => {
  const form = toTrialForm(terms)
  return {
    atEnd: form.atEnd,
    atEndPlanVersionId: form.atEndPlanVersionId,
    atEndOption: form.atEndOption,
    withoutCard: form.withoutCard,
    withoutCardPlanVersionId: form.withoutCardPlanVersionId,
    withoutCardOption: form.withoutCardOption,
  }
}

/**
 * The trial the chosen start offer gives: the plan's (a free plan's reverse trial included), a
 * catalog offer's, none without an offer or when the customer already had the plan's.
 */
export const chosenOfferTrial = ({
  startOfferMode = 'plan',
  planTrial,
  catalogTrial,
  withheld = false,
}: {
  startOfferMode?: StartOfferMode
  planTrial?: TrialTerms
  catalogTrial?: TrialTerms
  withheld?: boolean
}): TrialTerms | undefined => {
  switch (startOfferMode) {
    case 'plan':
      return withheld ? undefined : planTrial
    case 'catalog':
      return catalogTrial
    case 'none':
      return undefined
  }
}

/**
 * A start offer picked (the plan's, or a catalog offer in its place): its trial, when it has one,
 * replaces the trial chosen so far (none or one of its own); without one, the trial chosen stays.
 */
export const pickStartOffer = (
  offer: { mode: 'plan' } | { mode: 'catalog'; id: string },
  offerHasTrial: boolean
): Partial<TrialChoice> => ({
  startOfferMode: offer.mode,
  startOfferId: offer.mode === 'catalog' ? offer.id : undefined,
  ...(offerHasTrial
    ? {
        trialMode: 'plan' as const,
        trialDuration: undefined,
        trialUntil: undefined,
        trialFeaturesOf: undefined,
        trialEnd: undefined,
      }
    : {}),
})

/** Why the creation can't be sent as its start offer stands: a catalog offer not picked yet. */
export const startOfferIssue = (
  choice: Pick<TrialChoice, 'startOfferMode' | 'startOfferId'>
): string | undefined =>
  choice.startOfferMode === 'catalog' && !choice.startOfferId ? 'Pick an offer' : undefined

/**
 * The offer the creation asks for: nothing for the plan's, which the server gives unless the
 * customer already had it; none or a catalog offer explicitly. A catalog offer not picked is sent
 * as an empty id, refused, never read as the plan's.
 */
export const offerRequest = (
  choice: Pick<TrialChoice, 'startOfferMode' | 'startOfferId'>
): MessageInitShape<typeof OfferRequestSchema> | undefined => {
  switch (choice.startOfferMode ?? 'plan') {
    case 'plan':
      return undefined
    case 'none':
      return { offer: { case: 'none', value: true } }
    case 'catalog':
      return { offer: { case: 'offerId', value: choice.startOfferId ?? '' } }
  }
}

const endTerms = (end: TrialEnd) =>
  toTrialTerms({ days: 1, featuresOf: THIS_PLAN, card: 'required', ...end }, false)

/** The trial the creation asks for: left out, the chosen offer's (asked through `offerRequest`). */
export const trialRequest = (
  choice: TrialChoice
): MessageInitShape<typeof TrialRequestSchema> | undefined => {
  switch (choice.trialMode) {
    case 'plan':
      return undefined
    case 'none':
      return { trial: { case: 'none', value: true } }
    case 'custom': {
      const end = choice.trialEnd && endTerms(choice.trialEnd)
      return {
        trial: {
          case: 'custom',
          value: {
            length: choice.trialUntil
              ? { case: 'until', value: mapDatev2(choice.trialUntil) }
              : { case: 'days', value: choice.trialDuration ?? 0 },
            ...(choice.trialFeaturesOf === THIS_PLAN
              ? { ownFeatures: true }
              : choice.trialFeaturesOf
                ? { trialPlanId: choice.trialFeaturesOf }
                : {}),
            ...(end ? { atEnd: end.atEnd, missingPaymentMethod: end.withoutCard } : {}),
          },
        },
      }
    }
  }
}

/** What a trial's end does, in words, when it does more than convert and await payment. */
export const trialEndNote = (
  end: TrialEnd,
  planName: PlanNamer,
  optionName?: OptionNamer
): string | undefined => {
  const target = (planVersionId?: string, option?: string) =>
    switchTargetLabel(planVersionId, option, planName, optionName)
  switch (end.atEnd) {
    case 'manual':
      return 'decided at the end'
    case 'cancel':
      return 'cancels at the end'
    case 'switch':
      return `switches to ${target(end.atEndPlanVersionId, end.atEndOption)} at the end`
    case 'convert':
      switch (end.withoutCard) {
        case 'await_payment':
          return undefined
        case 'cancel':
          return 'no card → cancels'
        case 'convert':
          return 'no card → converts, invoice unpaid'
        case 'switch':
          return `no card → switches to ${target(end.withoutCardPlanVersionId, end.withoutCardOption)}`
      }
  }
}

/** The review's note on the free trial: when billing starts, then its end as its card says it. */
export const trialReviewNote = (billingStarts: string, endNote?: string) =>
  [`billing starts ${billingStarts}`, endNote].filter(Boolean).join(' · ')

/** The server's refusal of a trial or an offer the customer already had, else nothing. */
export const trialRefusal = (error: unknown): string | undefined => {
  if (!error) return undefined
  const message = rpcErrorMessage(error, '')
  return /already had this (trial|offer)/i.test(message) ? message : undefined
}

/**
 * Where a free trial can come from, as "+ Free trial" and its editor offer it: the plan's start
 * offer (`plan`), a catalog offer (its id) with a trial, and with it whatever else it gives.
 */
export interface TrialSource {
  key: string
  group: 'plan' | 'catalog'
  name: string
  /** All it gives, in words: "14-day trial · 20% off for 3 months". */
  detail: string
  trial: TrialTerms
}

/** A source's trial as a trial of its own compares to it. */
export const sourceTrial = (source: TrialSource): Omit<OwnTrial, 'until'> => ({
  days: source.trial.durationDays,
  featuresOf: source.trial.trialPlanId ?? THIS_PLAN,
  end: trialEndOf(source.trial),
})
