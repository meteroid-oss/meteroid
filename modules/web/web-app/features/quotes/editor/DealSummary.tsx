import { Skeleton, cn } from '@md/ui'
import { Loader2 } from 'lucide-react'

import { firstInvoiceShown, visibleRecurring } from '@/features/quotes/QuoteViewTotals'
import { RECURRING_NOTE, firstInvoiceLabel } from '@/features/quotes/quoteWording'
import { SubscriptionFeeBillingPeriod } from '@/rpc/api/subscriptions/v1/models_pb'
import { formatCurrencyNoRounding } from '@/utils/numbers'

import type { QuoteTotals } from '@/rpc/api/quotes/v1/models_pb'
import type { ReactNode } from 'react'

const PERIOD_LABELS: Record<SubscriptionFeeBillingPeriod, string> = {
  [SubscriptionFeeBillingPeriod.ONE_TIME]: 'One-time',
  [SubscriptionFeeBillingPeriod.MONTHLY]: 'Recurring, per month',
  [SubscriptionFeeBillingPeriod.QUARTERLY]: 'Recurring, per quarter',
  [SubscriptionFeeBillingPeriod.SEMIANNUAL]: 'Recurring, per half-year',
  [SubscriptionFeeBillingPeriod.YEARLY]: 'Recurring, per year',
}

const Row = ({ label, children }: { label: string; children: ReactNode }) => (
  <div className="flex items-baseline justify-between gap-3 text-sm">
    <span className="text-muted-foreground">{label}</span>
    <span className="text-right tabular-nums">{children}</span>
  </div>
)

interface DealSummaryProps {
  totals?: QuoteTotals
  isLoading: boolean
  isUpdating: boolean
  isError: boolean
  /** The server's reason, shown when the totals failed. */
  error?: string
  /** Why no totals can be computed yet, when the editor can't send its state. */
  pendingReason?: string
  className?: string
}

export const DealSummary = ({
  totals,
  isLoading,
  isUpdating,
  isError,
  error,
  pendingReason,
  className,
}: DealSummaryProps) => {
  const money = (amount: string) =>
    totals ? formatCurrencyNoRounding(amount, totals.currency) : amount

  const body = () => {
    if (pendingReason) {
      return <p className="text-sm text-muted-foreground">{pendingReason}</p>
    }
    if (totals) {
      const recurring = visibleRecurring(totals)
      const firstInvoice = firstInvoiceShown(totals)
      return (
        <div className="flex flex-col gap-2">
          {recurring.length === 0 && !totals.hasUsage && (
            <p className="text-sm text-muted-foreground">—</p>
          )}
          {recurring.map(total => {
            const discounted = Number(total.listAmount) !== Number(total.amount)
            return (
              <Row key={total.period} label={PERIOD_LABELS[total.period] ?? 'Recurring'}>
                {discounted && (
                  <span className="mr-1.5 text-xs text-muted-foreground line-through">
                    {money(total.listAmount)}
                  </span>
                )}
                {money(total.amount)}
              </Row>
            )
          })}
          {totals.hasUsage && <Row label="Usage">On consumption</Row>}
          {firstInvoice !== undefined && (
            <Row label={firstInvoiceLabel(totals.firstInvoiceOn)}>
              {money(firstInvoice)}
              <span className="ml-1 text-xs text-muted-foreground">+ tax</span>
            </Row>
          )}
          {totals.contract && (
            <Row label="Contract value">
              {money(totals.contract.total)}
              <span className="ml-1 text-xs text-muted-foreground">
                over {totals.contract.months} months
              </span>
            </Row>
          )}
          {recurring.length > 0 && (
            <p className="pt-1 text-xs text-muted-foreground">{RECURRING_NOTE}</p>
          )}
        </div>
      )
    }
    if (isError && !isLoading) {
      return (
        <p className="text-sm text-muted-foreground">
          {error ? `Unavailable: ${error}` : 'Unavailable'}
        </p>
      )
    }
    return (
      <div className="flex flex-col gap-2" aria-busy="true">
        <Skeleton height={16} />
        <Skeleton height={16} width="70%" />
        <Skeleton height={16} width="85%" />
      </div>
    )
  }

  return (
    // The app's section box (as the subscription page's): its title row over a rule, then the
    // totals, both 24px in.
    <div className={cn('overflow-hidden rounded-lg border border-border bg-card', className)}>
      <div className="flex h-10 items-center justify-between border-b border-border px-6">
        <span className="text-[13px] font-medium text-foreground">Deal summary</span>
        {isUpdating && totals && (
          <Loader2
            className="h-3.5 w-3.5 animate-spin text-muted-foreground"
            aria-label="Updating"
          />
        )}
      </div>
      <div className="px-6 py-4" aria-live="polite">
        {body()}
      </div>
    </div>
  )
}
