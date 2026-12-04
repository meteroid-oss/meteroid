import { create, equals, fromJson, toJson } from '@bufbuild/protobuf'

import {
  QuoteMilestoneSchema,
  QuotePaymentScheduleSchema,
  QuoteVolumeAgreementChoiceSchema,
} from '@/rpc/api/quotes/v1/models_pb'
import { MilestoneSchema } from '@/rpc/api/subscriptionphases/v1/subscriptionphases_pb'

import type {
  DetailedQuote,
  QuoteMilestone,
  QuotePaymentSchedule,
  QuoteVolumeAgreementChoice,
} from '@/rpc/api/quotes/v1/models_pb'
import type { Milestone } from '@/rpc/api/subscriptionphases/v1/subscriptionphases_pb'
import type { JsonValue } from '@bufbuild/protobuf'

/** What a quote signs beside its lines: its payment schedule, the volume agreement it joins. */
export interface QuoteExtras {
  milestones: Milestone[]
  /** Unset: none. */
  agreementId?: string
}

export const emptyExtras = (): QuoteExtras => ({ milestones: [] })

const milestoneOfQuote = (m: QuoteMilestone): Milestone =>
  create(MilestoneSchema, {
    label: m.label,
    amountSubunit: m.amountSubunit,
    due:
      m.due === 'DATE' && m.dueDate
        ? { case: 'onDate', value: m.dueDate }
        : m.due === 'EVENT'
          ? { case: 'onEvent', value: {} }
          : { case: 'onSignature', value: {} },
  })

export const extrasOfQuote = (quote: DetailedQuote): QuoteExtras => ({
  milestones: quote.milestones.map(milestoneOfQuote),
  agreementId: quote.volumeAgreement?.id,
})

/** The milestones as the quote's document states them. */
export const quoteMilestones = (milestones: Milestone[]): QuoteMilestone[] =>
  milestones.map(m =>
    create(QuoteMilestoneSchema, {
      label: m.label,
      amountSubunit: m.amountSubunit,
      due: m.due.case === 'onDate' ? 'DATE' : m.due.case === 'onEvent' ? 'EVENT' : 'SIGNATURE',
      dueDate: m.due.case === 'onDate' ? m.due.value : undefined,
    })
  )

const sameMilestones = (a: Milestone[], b: Milestone[]) =>
  a.length === b.length && a.every((m, i) => equals(MilestoneSchema, m, b[i]))

/**
 * What CreateQuote and UpdateQuote send: everything for a new quote; on an update (`stored`
 * given), only what changed, the rest kept as stored. An empty schedule or no agreement clears.
 */
export const extrasToProto = (
  extras: QuoteExtras,
  stored?: QuoteExtras
): {
  paymentSchedule?: QuotePaymentSchedule
  volumeAgreement?: QuoteVolumeAgreementChoice
} => ({
  paymentSchedule:
    stored && sameMilestones(extras.milestones, stored.milestones)
      ? undefined
      : create(QuotePaymentScheduleSchema, { milestones: extras.milestones }),
  volumeAgreement:
    stored && extras.agreementId === stored.agreementId
      ? undefined
      : create(QuoteVolumeAgreementChoiceSchema, { agreementId: extras.agreementId }),
})

// The milestones are protobuf messages: drafts store them as their proto JSON.
export const encodeExtras = (extras?: QuoteExtras): JsonValue | undefined =>
  extras && {
    milestones: extras.milestones.map(m => toJson(MilestoneSchema, m)),
    ...(extras.agreementId ? { agreementId: extras.agreementId } : {}),
  }

export const decodeExtras = (json: unknown): QuoteExtras | undefined => {
  if (!json || typeof json !== 'object') return undefined
  const { milestones, agreementId } = json as { milestones?: unknown; agreementId?: unknown }
  try {
    return {
      milestones: Array.isArray(milestones)
        ? milestones.map(m => fromJson(MilestoneSchema, m as JsonValue))
        : [],
      agreementId: typeof agreementId === 'string' ? agreementId : undefined,
    }
  } catch {
    return undefined
  }
}
