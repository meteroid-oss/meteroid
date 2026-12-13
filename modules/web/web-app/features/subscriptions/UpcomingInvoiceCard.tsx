import { ChevronDown, ChevronRight } from 'lucide-react'
import { useState } from 'react'

import { formatWalletAmount } from '@/features/credit/format'
import { NamedCreditUnitUsageNote } from '@/features/invoices/CreditUnitUsageNote'
import { lineShownName } from '@/features/invoices/invoiceSummary'
import { useCreditUnit } from '@/features/pricing/CreditUnitPriceFields'
import { bareNumber } from '@/features/subscriptions/UsageLineTable'
import { SubLineItem } from '@/rpc/api/invoices/v1/models_pb'
import { UpcomingInvoice } from '@/rpc/api/subscriptions/v1/subscriptions_pb'
import { parseAndFormatDate } from '@/utils/date'
import { formatCurrency, formatCurrencyNoRounding } from '@/utils/numbers'

import { UsageBarChart } from './UsageBarChart'

/**
 * Collapsible card for an invoice computed server-side: amendment previews (adjustment and
 * next-cycle invoices) and the first invoice of a subscription being created.
 */
export const InvoicePreviewCard = ({
  invoice,
  currency,
  subscriptionId,
  title,
  defaultExpanded = false,
  hideUsageDetails = false,
}: {
  invoice: UpcomingInvoice
  currency: string
  subscriptionId: string
  title: string
  defaultExpanded?: boolean
  // Suppress the per-line usage drill-down (chart). Used for previews of a not-yet-created
  // subscription, where there is no subscriptionId to fetch usage for.
  hideUsageDetails?: boolean
}) => {
  const [expanded, setExpanded] = useState(defaultExpanded)

  return (
    <div className="bg-contained rounded-lg border border-border shadow-sm">
      <button
        type="button"
        className="w-full p-4 flex items-center justify-between cursor-pointer hover:bg-muted/5 transition-colors"
        onClick={() => setExpanded(!expanded)}
      >
        <div className="flex items-center gap-3">
          {expanded ? (
            <ChevronDown className="h-4 w-4 text-muted-foreground" />
          ) : (
            <ChevronRight className="h-4 w-4 text-muted-foreground" />
          )}
          <div className="text-left">
            <h3 className="text-md font-medium text-foreground">{title}</h3>
            <div className="text-xs text-muted-foreground mt-0.5">
              {parseAndFormatDate(invoice.periodStart)} &mdash;{' '}
              {parseAndFormatDate(invoice.periodEnd)}
              {invoice.lineItems.length > 0 && (
                <span className="ml-2">
                  &middot; {invoice.lineItems.length} line item
                  {invoice.lineItems.length !== 1 ? 's' : ''}
                </span>
              )}
            </div>
          </div>
        </div>
        <div className="text-right">
          <div className="text-lg font-semibold text-foreground tabular-nums">
            {formatCurrency(Number(invoice.total), currency)}
          </div>
          {invoice.amountDue !== invoice.total && (
            <div className="text-xs text-muted-foreground">
              Due: {formatCurrency(Number(invoice.amountDue), currency)}
            </div>
          )}
        </div>
      </button>

      {expanded && (
        <InvoiceDetails
          invoice={invoice}
          currency={currency}
          subscriptionId={subscriptionId}
          hideUsageDetails={hideUsageDetails}
        />
      )}
    </div>
  )
}

const InvoiceDetails = ({
  invoice,
  currency,
  subscriptionId,
  hideUsageDetails = false,
}: {
  invoice: UpcomingInvoice
  currency: string
  subscriptionId: string
  hideUsageDetails?: boolean
}) => {
  return (
    <div className="border-t border-border">
      {/* Metadata */}
      <div className="px-4 py-3 flex gap-6 text-xs text-muted-foreground border-b border-border bg-muted/5">
        {/* The period billed: the invoice is issued after the entity's grace period, a day the
            preview does not know, so no issue date is claimed here. */}
        <span>
          {invoice.periodStart && invoice.periodEnd
            ? `Period: ${parseAndFormatDate(invoice.periodStart)} – ${parseAndFormatDate(invoice.periodEnd)}`
            : `For the period from ${parseAndFormatDate(invoice.invoiceDate)}`}
        </span>
        {invoice.dueDate && <span>Due: {parseAndFormatDate(invoice.dueDate)}</span>}
        <span>Net terms: {invoice.netTerms} days</span>
      </div>

      {/* Line items */}
      <div className="overflow-hidden">
        <table className="w-full">
          <thead className="border-b border-border">
            <tr>
              <th className="px-4 py-2 text-left text-xs font-medium text-muted-foreground">
                Item
              </th>
              <th className="px-4 py-2 text-right text-xs font-medium text-muted-foreground">
                Qty
              </th>
              <th className="px-4 py-2 text-right text-xs font-medium text-muted-foreground">
                Unit price
              </th>
              <th className="px-4 py-2 text-right text-xs font-medium text-muted-foreground">
                Subtotal
              </th>
            </tr>
          </thead>
          <tbody>
            {invoice.lineItems.map((line, idx) => (
              <LineItemRow
                key={line.id || idx}
                line={line}
                currency={currency}
                subscriptionId={subscriptionId}
                isLast={idx === invoice.lineItems.length - 1}
                hideUsageDetails={hideUsageDetails}
              />
            ))}
          </tbody>
        </table>
      </div>

      {/* Coupons */}
      {invoice.couponLineItems.length > 0 && (
        <div className="px-4 py-2 border-t border-border">
          {invoice.couponLineItems.map((coupon, idx) => (
            <div key={idx} className="flex justify-between text-sm py-1">
              <span className="text-muted-foreground">Coupon: {coupon.name}</span>
              <span className="text-success font-medium">
                -{formatCurrency(Number(coupon.total), currency)}
              </span>
            </div>
          ))}
        </div>
      )}

      {/* Totals */}
      <div className="px-4 py-3 border-t border-border bg-muted/5 space-y-1">
        <TotalRow label="Subtotal" amount={invoice.subtotal} currency={currency} />
        {invoice.discount > 0 && (
          <TotalRow label="Discount" amount={-invoice.discount} currency={currency} />
        )}
        {invoice.promotionalCredits > 0 && (
          <TotalRow label="Free credit" amount={-invoice.promotionalCredits} currency={currency} />
        )}
        {invoice.taxAmount > 0 && (
          <TotalRow label="Tax" amount={invoice.taxAmount} currency={currency} />
        )}
        <div className="flex justify-between text-sm font-semibold pt-1 border-t border-border">
          <span>Total</span>
          <span className="tabular-nums">{formatCurrency(Number(invoice.total), currency)}</span>
        </div>
        {invoice.appliedCredits > 0 && (
          <TotalRow label="Credits applied" amount={-invoice.appliedCredits} currency={currency} />
        )}
        {invoice.amountDue !== invoice.total && (
          <div className="flex justify-between text-sm font-semibold text-foreground">
            <span>Amount due</span>
            <span className="tabular-nums">
              {formatCurrency(Number(invoice.amountDue), currency)}
            </span>
          </div>
        )}
      </div>
    </div>
  )
}

const TotalRow = ({
  label,
  amount,
  currency,
}: {
  label: string
  amount: bigint | number
  currency: string
}) => (
  <div className="flex justify-between text-sm text-muted-foreground">
    <span>{label}</span>
    <span className="tabular-nums">{formatCurrency(Number(amount), currency)}</span>
  </div>
)

interface LineItemRowProps {
  line: UpcomingInvoice['lineItems'][number]
  currency: string
  subscriptionId: string
  isLast: boolean
  hideUsageDetails?: boolean
}

const LineItemRow = ({
  line,
  currency,
  subscriptionId,
  isLast,
  hideUsageDetails = false,
}: LineItemRowProps) => {
  const [showUsage, setShowUsage] = useState(false)
  // A fee's few tiers or packs (seats, a fixed quantity) show open; usage tiers on request.
  const [showSubLines, setShowSubLines] = useState(!line.metricId)
  // When usage details are hidden (preview without a subscription), treat metered lines like
  // any other line: no drill-down toggle, normal row borders.
  const hasMetric = Boolean(line.metricId) && !hideUsageDetails
  // A line priced in a credit unit carries its tier or matrix breakdown in credits.
  const credit = line.creditUnit
  const unit = useCreditUnit(credit?.creditUnitId)
  const subLines = credit ? credit.subLineItems : line.subLineItems
  const hasSubLines = subLines.length > 0
  // A line priced by tiers or packs still shows its quantity; its sublines show the rates.
  const showQuantity = !hasSubLines || Boolean(line.quantity)
  const subTotal = (minor: bigint) =>
    credit
      ? formatWalletAmount(minor, {
          currency: credit.code,
          creditUnit: {
            name: unit?.name ?? credit.code,
            pluralName: unit?.pluralName ?? credit.code,
            precision: credit.precision,
          },
        })
      : formatCurrency(Number(minor), currency)
  const subPrice = (value: string) =>
    credit ? bareNumber(value) : formatCurrencyNoRounding(value, currency)

  return (
    <>
      {/* Component header row */}
      <tr className={!isLast && !hasSubLines && !hasMetric ? 'border-b border-border/50' : ''}>
        <td className="px-4 pt-2 pb-1 text-sm" colSpan={showQuantity ? 1 : 3}>
          <div className="flex items-center gap-1.5">
            <span className="font-medium text-foreground">{lineShownName(line)}</span>
            {line.isProrated && (
              <span className="text-[10px] bg-muted text-muted-foreground px-1 rounded">
                prorated
              </span>
            )}
          </div>
          {line.startDate && line.endDate && (
            <div className="text-[11px] text-muted-foreground">
              {parseAndFormatDate(line.startDate)} &mdash; {parseAndFormatDate(line.endDate)}
            </div>
          )}
          {line.description && (
            <div className="text-[11px] text-muted-foreground">{line.description}</div>
          )}
          {line.creditUnit && <NamedCreditUnitUsageNote credit={line.creditUnit} />}
        </td>
        {showQuantity && (
          <>
            <td className="px-4 pt-2 pb-1 text-sm text-right text-muted-foreground tabular-nums">
              {line.quantity ?? '-'}
            </td>
            <td className="px-4 pt-2 pb-1 text-sm text-right text-muted-foreground tabular-nums">
              {line.unitPrice
                ? formatCurrencyNoRounding(line.unitPrice, currency)
                : hasSubLines
                  ? ''
                  : '-'}
            </td>
          </>
        )}
        <td className="px-4 pt-2 pb-1 text-sm text-right font-medium text-foreground tabular-nums">
          {formatCurrency(Number(line.subtotal), currency)}
        </td>
      </tr>

      {/* Subline toggle + rows */}
      {hasSubLines && (
        <>
          <tr>
            <td colSpan={4} className="px-4 pb-1">
              <button
                className="text-[11px] text-brand hover:underline cursor-pointer flex items-center gap-1"
                onClick={() => setShowSubLines(!showSubLines)}
              >
                <ChevronDown
                  className={`h-3 w-3 transition-transform ${showSubLines ? '' : '-rotate-90'}`}
                />
                {showSubLines
                  ? 'Hide breakdown'
                  : `${subLines.length} line ${subLines.length === 1 ? 'item' : 'items'}`}
              </button>
            </td>
          </tr>
          {showSubLines &&
            subLines.map((sub, idx) => (
              <tr key={idx}>
                <td className="pl-8 pr-4 py-0.5 text-[12px] text-muted-foreground">
                  {formatSubLineName(sub)}
                </td>
                <td
                  colSpan={2}
                  className="px-4 py-0.5 text-[12px] text-right text-muted-foreground/70 tabular-nums"
                >
                  {sub.quantity && sub.unitPrice && Number(sub.unitPrice) !== 0
                    ? `${sub.quantity} × ${subPrice(sub.unitPrice)}`
                    : ''}
                </td>
                <td className="px-4 py-0.5 text-[12px] text-right text-muted-foreground tabular-nums">
                  {subTotal(sub.total)}
                </td>
              </tr>
            ))}
        </>
      )}

      {/* Usage details toggle + chart */}
      {hasMetric && (
        <tr className={!isLast ? 'border-b border-border/50' : ''}>
          <td colSpan={4} className="px-4 pt-0.5 pb-2">
            <button
              className="text-[11px] text-brand hover:underline cursor-pointer flex items-center gap-1"
              onClick={() => setShowUsage(!showUsage)}
            >
              <ChevronDown
                className={`h-3 w-3 transition-transform ${showUsage ? '' : '-rotate-90'}`}
              />
              {showUsage ? 'Hide usage details' : 'Show usage details'}
            </button>
            {showUsage && line.metricId && (
              <div className="mt-2">
                <UsageBarChart
                  subscriptionId={subscriptionId}
                  metricId={line.metricId}
                  startDate={line.startDate || undefined}
                  endDate={line.endDate || undefined}
                  groupByDimensions={
                    Object.keys(line.groupByDimensions).length > 0
                      ? line.groupByDimensions
                      : undefined
                  }
                />
              </div>
            )}
          </td>
        </tr>
      )}

      {/* Bottom border for items without metric toggle */}
      {!hasMetric && hasSubLines && !isLast && (
        <tr className="border-b border-border/50">
          <td colSpan={4} className="h-0" />
        </tr>
      )}
    </>
  )
}

function formatSubLineName(sub: SubLineItem): string {
  if (sub.sublineAttributes.case === 'matrix') {
    const m = sub.sublineAttributes.value
    return m.dimension2Value ? `${m.dimension1Value} / ${m.dimension2Value}` : m.dimension1Value
  }
  return sub.name
}
