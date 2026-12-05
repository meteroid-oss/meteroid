import { clone, create, fromJson, toJson } from '@bufbuild/protobuf'

import { QuoteScheduleSchema } from '@/rpc/api/quotes/v1/models_pb'
import {
  PhaseMinimum_Mode,
  PhasePromotionSchema,
  PhaseTermsSchema,
  PlanPhaseTemplateSchema,
  QuoteTermSchema,
} from '@/rpc/api/subscriptionphases/v1/subscriptionphases_pb'

import type { DetailedQuote, QuoteSchedule } from '@/rpc/api/quotes/v1/models_pb'
import type {
  PhasePromotion,
  PhaseTerms,
  PlanPhaseTemplate,
  QuoteTerm,
} from '@/rpc/api/subscriptionphases/v1/subscriptionphases_pb'
import type { JsonValue } from '@bufbuild/protobuf'

/** A quote's price schedule and contract term as the editor holds them, saved with the quote. */
export interface QuoteScheduleState {
  phases: PlanPhaseTemplate[]
  term?: QuoteTerm
  /** The plan version whose default term the editor offered. */
  prefilledFrom?: string
}

export const emptySchedule = (): QuoteScheduleState => ({ phases: [] })

export const scheduleOfQuote = (quote: DetailedQuote): QuoteScheduleState => ({
  phases: [...(quote.schedule?.phases ?? [])],
  term: quote.schedule?.term,
})

/** What CreateQuote and UpdateQuote send; unset keeps what is stored. */
export const scheduleToProto = (schedule?: QuoteScheduleState): QuoteSchedule | undefined =>
  schedule && create(QuoteScheduleSchema, { phases: schedule.phases, term: schedule.term })

export const encodeSchedule = (schedule?: QuoteScheduleState): JsonValue | undefined =>
  schedule && toJson(QuoteScheduleSchema, scheduleToProto(schedule)!)

export const decodeSchedule = (json: unknown): QuoteScheduleState | undefined => {
  if (!json || typeof json !== 'object') return undefined
  try {
    const decoded = fromJson(QuoteScheduleSchema, json as JsonValue)
    return { phases: decoded.phases, term: decoded.term }
  } catch {
    return undefined
  }
}

export const hasSchedule = (schedule?: QuoteScheduleState) =>
  Boolean(schedule && (schedule.phases.length > 0 || schedule.term))

/**
 * What the schedule rules out in the subscription terms: a term ends the subscription, so no end
 * date; a term or a later phase renews on the start day, so no other billing day.
 */
export const scheduleRules = (schedule?: QuoteScheduleState) => ({
  endsWithTerm: Boolean(schedule?.term),
  renewsOnStartDay:
    Boolean(schedule?.term) || (schedule?.phases.some(phase => phase.offsetMonths > 0) ?? false),
})

/** Whole months from `start` to `end` on the same day of the month, else undefined. */
export const wholeMonthsBetween = (start?: Date, end?: Date): number | undefined => {
  if (!start || !end || start.getDate() !== end.getDate()) return undefined
  const months = (end.getFullYear() - start.getFullYear()) * 12 + end.getMonth() - start.getMonth()
  return months > 0 ? months : undefined
}

export const newTerm = (termMonths = 12): QuoteTerm =>
  create(QuoteTermSchema, {
    termMonths,
    autoRenew: true,
    // Renews for the same length, unless chosen otherwise.
    renewalMonths: termMonths,
    noticeDays: Math.min(30, maxNoticeDays(termMonths)),
  })

/** The longest notice a commitment of `termMonths` takes: shorter than it, as the server asks. */
export const maxNoticeDays = (termMonths: number) => termMonths * 28 - 1

/**
 * `term` lasting `termMonths`: a renewal for the same length follows it, and its notice is cut
 * to fit a short commitment.
 */
export const withLength = (term: QuoteTerm, termMonths: number): QuoteTerm => {
  const next = clone(QuoteTermSchema, term)
  if (next.renewalMonths === next.termMonths) next.renewalMonths = termMonths
  next.termMonths = termMonths
  next.noticeDays = Math.min(next.noticeDays, maxNoticeDays(termMonths))
  return next
}

/** A length as people say it: "6 months", "1 year", "18 months", "2 years". */
export const lengthWords = (n: number) =>
  n % 12 === 0 ? `${n / 12} year${n === 12 ? '' : 's'}` : `${n} month${n === 1 ? '' : 's'}`

/** "1 year · renews for 1 year · 30 days' notice · +3% at each renewal". */
export const termWords = (term: QuoteTerm) =>
  [
    lengthWords(term.termMonths),
    term.autoRenew ? `renews for ${lengthWords(term.renewalMonths)}` : 'ends with the term',
    term.autoRenew && term.noticeDays > 0 && `${term.noticeDays} days' notice`,
    term.autoRenew && term.upliftPercent && `+${term.upliftPercent}% at each renewal`,
  ]
    .filter(Boolean)
    .join(' · ')

/** A percentage off the whole invoice for the first months: the first phase's promotion. */
export interface IntroDiscount {
  percent: string
  months: number
}

const isIntro = (promotion: PhasePromotion) =>
  promotion.definition.case === 'discount' &&
  promotion.definition.value.discount.case === 'percentage' &&
  promotion.definition.value.addOnIds.length === 0 &&
  promotion.months !== undefined

const firstIndex = (phases: PlanPhaseTemplate[]) =>
  phases.findIndex(phase => phase.offsetMonths === 0)

export const introDiscountOf = (phases: PlanPhaseTemplate[]): IntroDiscount | undefined => {
  const first = phases[firstIndex(phases)]
  const promotion = first?.terms?.promotions.find(isIntro)
  if (!promotion || promotion.definition.case !== 'discount') return undefined
  const discount = promotion.definition.value.discount
  return discount.case === 'percentage'
    ? { percent: discount.value, months: promotion.months ?? 0 }
    : undefined
}

const emptyTerms = (terms?: PhaseTerms) =>
  !terms ||
  (terms.components.length === 0 &&
    terms.addOns.length === 0 &&
    terms.minSeats.length === 0 &&
    terms.promotions.length === 0 &&
    !terms.plan &&
    (terms.minimum?.mode ?? PhaseMinimum_Mode.KEPT) === PhaseMinimum_Mode.KEPT)

/**
 * The phases with `intro` as the first phase's discount, replacing any it had; a first phase made
 * only to carry it goes when it is removed.
 */
export const withIntroDiscount = (
  phases: PlanPhaseTemplate[],
  intro: IntroDiscount | undefined
): PlanPhaseTemplate[] => {
  const index = firstIndex(phases)
  const first = index >= 0 ? phases[index] : undefined
  const kept = (first?.terms?.promotions ?? []).filter(p => !isIntro(p))
  const promotions = intro
    ? [
        ...kept,
        create(PhasePromotionSchema, {
          definition: {
            case: 'discount',
            value: { discount: { case: 'percentage', value: intro.percent } },
          },
          months: intro.months,
        }),
      ]
    : kept
  const next = create(PlanPhaseTemplateSchema, {
    offsetMonths: 0,
    label: first?.label,
    terms: create(PhaseTermsSchema, first?.terms ? { ...first.terms, promotions } : { promotions }),
  })
  if (!first) return intro ? [next, ...phases] : phases
  if (!intro && !next.label && emptyTerms(next.terms)) return phases.filter((_, i) => i !== index)
  return phases.map((phase, i) => (i === index ? next : phase))
}

/** Whether the phases ramp: more than a first phase carrying the intro discount alone. */
export const hasRamp = (phases: PlanPhaseTemplate[]) =>
  phases.some(
    phase =>
      phase.offsetMonths > 0 ||
      Boolean(phase.label) ||
      !emptyTerms(
        phase.terms && {
          ...phase.terms,
          promotions: phase.terms.promotions.filter(p => !isIntro(p)),
        }
      )
  )

/** Why the intro discount can't be sent as typed; undefined when it can. */
export const introDiscountError = (intro: IntroDiscount): string | undefined => {
  const percent = Number(intro.percent)
  if (intro.percent.trim() === '' || !Number.isFinite(percent) || percent <= 0 || percent > 100)
    return 'A discount is above 0 and at most 100%'
  if (!Number.isInteger(intro.months) || intro.months < 1) return 'It lasts 1 month or more'
  return undefined
}

/** What the server refuses of a term as typed, in its words; empty when it can be sent. */
export const termIssues = (term: QuoteTerm): string[] => {
  const issues: string[] = []
  const inRange = (n: number) => Number.isInteger(n) && n >= 1 && n <= 120
  if (!inRange(term.termMonths) || (term.autoRenew && !inRange(term.renewalMonths)))
    issues.push('A term and its renewal last 1 to 120 months')
  if (term.autoRenew && term.noticeDays > maxNoticeDays(term.termMonths))
    issues.push(
      `The notice is at most ${maxNoticeDays(term.termMonths)} days for a ${lengthWords(term.termMonths)} commitment`
    )
  const uplift = term.upliftPercent
  if (uplift !== undefined && !(/^\d+(\.\d+)?$/.test(uplift) && Number(uplift) <= 100))
    issues.push('The uplift is 0 to 100%')
  return issues
}
