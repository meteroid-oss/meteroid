import { expires, formatWalletAmount, rollsOver } from '@/features/credit/format'
import { customerDay } from '@/lib/utils/customerDay'
import { formatDateOnly } from '@/lib/utils/date'
import { CreditGrantKind } from '@/rpc/api/wallets/v1/models_pb'

import type { WalletDenomination } from '@/features/credit/format'
import type { CreditGroup } from '@/rpc/api/wallets/v1/models_pb'

export type CreditGroupRow = {
  key: string
  label: string
  /** What the subscription the credit belongs to is for, e.g. "Site s2". */
  scopeLabel?: string
  amount: string
  scheduled?: string
  paysFor: string
  lapse?: string
  rollover?: string
}

/**
 * A wallet's credit groups worded for display: each with its own amount, expiry and use.
 * With each grant's unbilled usage, a group's amount is what is left after it, as its grants say.
 */
export const creditGroupRows = (
  groups: CreditGroup[],
  denomination: WalletDenomination,
  scopeLabels: Map<string, string> = new Map(),
  unbilledByGrant?: Map<string, bigint>
): CreditGroupRow[] =>
  groups.map(group => {
    const amount = (minor: bigint) => formatWalletAmount(minor, denomination)
    // Plan credit renews each period, so its lapse reads as a reset.
    const lapse = !group.nextLapseAt
      ? undefined
      : group.kind === CreditGrantKind.INCLUDED
        ? `Resets ${formatDateOnly(customerDay(group.nextLapseAt))}`
        : group.nextLapseAmount > 0n && group.nextLapseAmount < group.available
          ? `${amount(group.nextLapseAmount)} ${expires(group.nextLapseAmount, denomination.creditUnit)} ${formatDateOnly(customerDay(group.nextLapseAt))}`
          : `Expires ${formatDateOnly(customerDay(group.nextLapseAt))}`
    const rollover = group.rollover
      ? group.rollover.maxAmount !== undefined
        ? `Up to ${amount(group.rollover.maxAmount)} ${rollsOver(group.rollover.maxAmount, denomination.creditUnit)} for ${group.rollover.term}`
        : `All of it rolls over for ${group.rollover.term}`
      : undefined
    return {
      key: `${group.kind}-${group.subscriptionId ?? 'any'}-${group.appliesTo}-${group.productIds.join(',')}`,
      label: group.label,
      scopeLabel: group.subscriptionId ? scopeLabels.get(group.subscriptionId) : undefined,
      amount: amount(
        group.available -
          (unbilledByGrant
            ? group.creditGrantIds.reduce((sum, id) => sum + (unbilledByGrant.get(id) ?? 0n), 0n)
            : 0n)
      ),
      scheduled: group.upcoming > 0n ? `+ ${amount(group.upcoming)} scheduled` : undefined,
      paysFor: group.paysFor,
      lapse,
      rollover,
    }
  })
