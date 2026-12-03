import { Skeleton } from '@md/ui'

import { creditGroupRows } from '@/features/credit/creditGroups'
import { IslandRow } from '@/features/pricing/lines/Island'

import type { ActivityState } from '@/features/credit/CreditGrantsTable'
import type { WalletDenomination } from '@/features/credit/format'
import type { CreditGroup } from '@/rpc/api/wallets/v1/models_pb'

/**
 * The wallet's credit split by kind, a row each (straight in the wallet's frame, each with the
 * hairline above it): what is left, when it lapses, what rolls over.
 */
export const CreditGroupsList = ({
  groups,
  denomination,
  scopeLabels,
  unbilledByGrant,
  activityState,
}: {
  groups: CreditGroup[]
  denomination: WalletDenomination
  scopeLabels: Map<string, string>
  unbilledByGrant: Map<string, bigint>
  /** Without the grants' usage, a group shows its credit on account, and says so. */
  activityState: ActivityState
}) => {
  const rows = creditGroupRows(
    groups,
    denomination,
    scopeLabels,
    activityState === 'ready' ? unbilledByGrant : undefined
  )
  // Groups of one kind differ only by what they pay, so that is named then.
  const sharedLabels = new Set(
    rows.filter((row, i) => rows.findIndex(r => r.label === row.label) !== i).map(r => r.label)
  )
  return (
    <>
      {rows.map(row => {
        const lines = [
          sharedLabels.has(row.label) ? row.paysFor : undefined,
          [row.lapse, row.scheduled].filter(Boolean).join(' · '),
          row.rollover,
        ].filter(Boolean)
        return (
          <IslandRow
            key={row.key}
            title={row.scopeLabel ? `${row.label} · ${row.scopeLabel}` : row.label}
            meta={lines.length > 0 ? lines.join(' · ') : undefined}
          >
            {activityState === 'loading' ? (
              <Skeleton height={16} width={72} />
            ) : (
              <span className="text-[13px] font-medium text-foreground">
                {row.amount}
                {activityState === 'error' && (
                  <span className="ml-1 text-xs font-normal text-muted-foreground">on account</span>
                )}
              </span>
            )}
          </IslandRow>
        )
      })}
    </>
  )
}
