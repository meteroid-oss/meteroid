import Decimal from 'decimal.js'

import { UnratedUsageChip } from '@/features/credit/UnratedUsageChip'
import { walletHealthKey } from '@/features/credit/WalletStatusBadge'
import { creditUnitName, formatWalletAmount } from '@/features/credit/format'
import { unratedUsage } from '@/features/credit/unratedUsage'
import { liveUpdatingDescription, walletHealthDescription } from '@/features/credit/walletStatus'
import { useCreditUnit } from '@/features/pricing/CreditUnitPriceFields'
import { ISLAND_LABEL } from '@/features/pricing/lines/editorStyles'
import { currencyPrecision } from '@/lib/data/currency-precision'
import { formatCurrency } from '@/lib/utils/numbers'

import type { Wallet } from '@/rpc/api/wallets/v1/models_pb'

/** "≈ $124.00" for credits, at the customer's agreed price, else the unit's only price. */
const useMoneyEquivalent = (wallet: Wallet, balance: bigint): string | undefined => {
  const unit = useCreditUnit(wallet.creditUnit?.id)
  const label = wallet.creditUnit
  const value =
    wallet.unitPrice ??
    (unit?.prices.length === 1
      ? { currency: unit.prices[0].currency, unitPrice: unit.prices[0].unitPrice }
      : undefined)
  if (!label || !value || balance <= 0n) return undefined
  try {
    const minor = new Decimal(balance.toString())
      .div(new Decimal(10).pow(label.precision))
      .mul(value.unitPrice)
      .mul(new Decimal(10).pow(currencyPrecision(value.currency)))
      .toDecimalPlaces(0)
    return minor.gt(0) ? `≈ ${formatCurrency(BigInt(minor.toFixed()), value.currency)}` : undefined
  } catch {
    return undefined
  }
}

/** What one subscription can spend of the wallet. */
export type ScopedBalance = { balance: bigint; subscription: string }

/** The wallet's balance (credit on account less unbilled usage), or with `scoped` what one
 * subscription can spend of it. `notes` follow the wallet's own. Its name and status head the
 * section it is in. */
export const WalletBalanceSummary = ({
  wallet,
  scoped,
  notes: extraNotes = [],
}: {
  wallet: Wallet
  scoped?: ScopedBalance
  notes?: string[]
}) => {
  const amount = (minor: bigint) => formatWalletAmount(minor, wallet)
  const live = wallet.live
  const stale = !!live?.stale
  const key = walletHealthKey(wallet.status)
  const balance = scoped ? scoped.balance : live ? live.availableAfterUsage : wallet.available
  const equivalent = useMoneyEquivalent(wallet, balance)
  const unrated = unratedUsage([wallet])
  const notes = scoped
    ? [`What ${scoped.subscription} can spend: its own and the customer-wide credit`]
    : [
        live && !stale && live.uncoveredUsage > 0n
          ? `${amount(live.uncoveredUsage)} beyond credit, billed`
          : undefined,
        wallet.pending > 0n ? `${amount(wallet.pending)} scheduled` : undefined,
        ...extraNotes,
      ].filter(Boolean)

  return (
    <div className="flex min-w-0 flex-col gap-1">
      <div className="flex min-w-0 items-center justify-between gap-2">
        <span className={ISLAND_LABEL}>{scoped ? 'Available to the subscription' : 'Balance'}</span>
        <UnratedUsageChip metrics={unrated} />
      </div>
      <div className="font-display text-[28px] font-medium leading-tight tracking-tight tabular-nums">
        {stale ? (
          <span className="text-muted-foreground">Updating…</span>
        ) : (
          <>
            {formatWalletAmount(balance, wallet, { bare: true })}
            {wallet.creditUnit && (
              <span className="ml-1.5 text-base font-medium text-muted-foreground">
                {creditUnitName(balance, wallet.creditUnit)}
              </span>
            )}
            {equivalent && (
              <span className="ml-2 text-sm font-normal text-muted-foreground">({equivalent})</span>
            )}
          </>
        )}
      </div>
      {stale ? (
        <p className="text-xs text-muted-foreground">{liveUpdatingDescription}</p>
      ) : (
        notes.length > 0 && (
          <p className="text-xs text-muted-foreground tabular-nums">{notes.join(' · ')}</p>
        )
      )}
      {!stale && (key === 'depleted' || key === 'blocked') && (
        <p className={key === 'blocked' ? 'text-xs text-destructive' : 'text-xs text-warning'}>
          {walletHealthDescription[key]}
        </p>
      )}
    </div>
  )
}
