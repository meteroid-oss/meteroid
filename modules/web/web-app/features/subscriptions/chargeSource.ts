import { formatDateOnly } from '@/lib/utils/date'
import { FeeStructure_BillingType } from '@/rpc/api/prices/v1/models_pb'
import { ChargeSource_Kind } from '@/rpc/api/subscriptions/v1/models_pb'

import type { CurrentPhase } from '@/edition/types'
import type { ChargeSource, SubscriptionFee } from '@/rpc/api/subscriptions/v1/models_pb'

/** "Standard phase", "Amended Nov 20, 2026", "As sold": where a row's price comes from. */
export const chargeSourceLabel = (source: ChargeSource | undefined): string | undefined => {
  if (!source) return undefined
  switch (source.kind) {
    case ChargeSource_Kind.AS_SOLD:
      return 'As sold'
    case ChargeSource_Kind.PHASE:
      return source.phaseLabel ? `${source.phaseLabel} phase` : 'Phase'
    case ChargeSource_Kind.AMENDMENT:
      return `Amended ${formatDateOnly(source.since)}`
    case ChargeSource_Kind.PLAN_CHANGE:
      return `Plan changed ${formatDateOnly(source.since)}`
    case ChargeSource_Kind.DATED:
      return `Dated from ${formatDateOnly(source.since)}`
    default:
      return undefined
  }
}

/** The labels a card shows: none while every row is as sold, else one per row. */
export const chargeSourceLabels = (
  sources: (ChargeSource | undefined)[]
): (string | undefined)[] =>
  sources.every(source => !source || source.kind === ChargeSource_Kind.AS_SOLD)
    ? sources.map(() => undefined)
    : sources.map(chargeSourceLabel)

/** "Standard · since Oct 12, 2026 · no end date", or "· Year 2 from Jun 12, 2027". */
export const phaseHeading = (phase: CurrentPhase): string =>
  [
    phase.label,
    `since ${formatDateOnly(phase.from)}`,
    phase.next
      ? `${phase.next.label} from ${formatDateOnly(phase.next.from)}`
      : phase.until
        ? `until ${formatDateOnly(phase.until)}`
        : 'no end date',
    phase.prorated ? 'from inside a period' : undefined,
  ]
    .filter(Boolean)
    .join(' · ')

/** When a fee bills its period: "in advance", "in arrears"; none for what bills once or credits. */
export const billingTiming = (fee: SubscriptionFee | undefined): string | undefined => {
  switch (fee?.fee.case) {
    case 'rate':
    case 'slot':
      return 'in advance'
    case 'capacity':
      return 'in advance, overage in arrears'
    case 'usage':
      return 'in arrears'
    case 'recurring':
      return fee.fee.value.billingType === FeeStructure_BillingType.ARREAR
        ? 'in arrears'
        : 'in advance'
    default:
      return undefined
  }
}
