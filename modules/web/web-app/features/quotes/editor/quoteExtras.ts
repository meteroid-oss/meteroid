import { create } from '@bufbuild/protobuf'

import { QuoteVolumeAgreementChoiceSchema } from '@/rpc/api/quotes/v1/models_pb'

import type { DetailedQuote, QuoteVolumeAgreementChoice } from '@/rpc/api/quotes/v1/models_pb'
import type { JsonValue } from '@bufbuild/protobuf'

/** What a quote signs beside its lines: the volume agreement it joins. */
export interface QuoteExtras {
  /** Unset: none. */
  agreementId?: string
}

export const emptyExtras = (): QuoteExtras => ({})

export const extrasOfQuote = (quote: DetailedQuote): QuoteExtras => ({
  agreementId: quote.volumeAgreement?.id,
})

/**
 * What CreateQuote and UpdateQuote send: everything for a new quote; on an update (`stored`
 * given), only what changed, the rest kept as stored. No agreement clears.
 */
export const extrasToProto = (
  extras: QuoteExtras,
  stored?: QuoteExtras
): { volumeAgreement?: QuoteVolumeAgreementChoice } => ({
  volumeAgreement:
    stored && extras.agreementId === stored.agreementId
      ? undefined
      : create(QuoteVolumeAgreementChoiceSchema, { agreementId: extras.agreementId }),
})

export const encodeExtras = (extras?: QuoteExtras): JsonValue | undefined =>
  extras && (extras.agreementId ? { agreementId: extras.agreementId } : {})

// A draft saved with a payment schedule decodes without it: schedules are not authored (R-197).
export const decodeExtras = (json: unknown): QuoteExtras | undefined => {
  if (!json || typeof json !== 'object') return undefined
  const { agreementId } = json as { agreementId?: unknown }
  return { agreementId: typeof agreementId === 'string' ? agreementId : undefined }
}
