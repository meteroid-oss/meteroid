import {
  Button,
  Skeleton,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@md/ui'
import { ReceiptText, RefreshCw, TriangleAlert } from 'lucide-react'
import { useState } from 'react'
import { Link } from 'react-router'

import { SectionEmptyState } from '@/components/empty-state/SectionEmptyState'
import {
  ContainedTableSection,
  compactTable,
} from '@/features/customers/cards/ContainedTableSection'
import { InvoiceStateBadge } from '@/features/invoices/InvoiceStatusBadge'
import { invoiceRowState } from '@/features/invoices/invoiceState'
import { invoiceAfterCredit } from '@/features/subscriptions/subscriptionOverview'
import { useBasePath } from '@/hooks/useBasePath'
import { useQuery } from '@/lib/connectrpc'
import { formatDateOnly } from '@/lib/utils/date'
import { formatCurrency } from '@/lib/utils/numbers'
import { listInvoices } from '@/rpc/api/invoices/v1/invoices-InvoicesService_connectquery'

import type { Invoice } from '@/rpc/api/invoices/v1/models_pb'

const PAGE_SIZE = 6

const AfterCredit = ({ invoice, now }: { invoice: Invoice; now: Date }) => {
  const money = (minor: bigint) => formatCurrency(minor, invoice.currency)
  const after = invoiceAfterCredit(invoice)
  switch (after.kind) {
    case 'none':
      return <>—</>
    case 'draft':
      return <span className="text-muted-foreground">{money(after.amount)} · draft</span>
    case 'settled':
      return <>{money(after.amount)}</>
    case 'due': {
      const late = ['overdue', 'failed'].includes(invoiceRowState(invoice, now).kind)
      return <span className={late ? 'text-warning' : undefined}>{money(after.amount)} due</span>
    }
  }
}

export const SubscriptionInvoicesTable = ({
  subscriptionLocalId,
  chargeAutomatically,
  hasMinimum,
  firstInvoiceDate,
  billsNothing = false,
}: {
  subscriptionLocalId: string
  chargeAutomatically: boolean
  /** Shows the minimum-commitment shortfall each invoice's total includes. */
  hasMinimum: boolean
  /** When no invoice exists yet, the date the first one is issued. */
  firstInvoiceDate?: string
  /** Its plan bills nothing, so no invoice is written. */
  billsNothing?: boolean
}) => {
  const basePath = useBasePath()
  const [now] = useState(() => new Date())
  const [limit, setLimit] = useState(PAGE_SIZE)
  const query = useQuery(listInvoices, {
    subscriptionId: subscriptionLocalId,
    pagination: { perPage: limit, page: 0 },
  })

  const invoices = query.data?.invoices ?? []
  const totalItems = query.data?.paginationMeta?.totalItems ?? invoices.length
  const anyCredit = invoices.some(i => i.appliedCredits > 0n)

  // The rows laid out as the customer page's tables: 24px in on the left, 32px column headers.
  const tableClass = compactTable

  return (
    <ContainedTableSection
      title="Invoices"
      headerExtra={
        <Link
          to={`${basePath}/invoices?subscription=${encodeURIComponent(subscriptionLocalId)}`}
          className="text-[13px] text-muted-foreground hover:text-foreground"
        >
          All invoices →
        </Link>
      }
    >
      {query.isLoading ? (
        <div className="p-4">
          <Skeleton height={120} />
        </div>
      ) : query.isError ? (
        <SectionEmptyState
          framed={false}
          icon={<TriangleAlert />}
          title="Invoices could not be loaded"
          action={
            <Button size="sm" variant="secondary" onClick={() => query.refetch()}>
              Try again
            </Button>
          }
        >
          Something went wrong while fetching this subscription&apos;s invoices.
        </SectionEmptyState>
      ) : invoices.length === 0 && billsNothing ? (
        <SectionEmptyState
          framed={false}
          icon={<ReceiptText />}
          title="No invoice · nothing to bill"
        >
          Its plan bills nothing, so no invoice is written. Invoices appear here if that changes.
        </SectionEmptyState>
      ) : invoices.length === 0 ? (
        <SectionEmptyState framed={false} icon={<ReceiptText />} title="No invoices yet">
          {firstInvoiceDate
            ? `The first invoice is issued on ${formatDateOnly(firstInvoiceDate)}. Invoices for this subscription appear here as they are issued.`
            : 'Invoices for this subscription appear here as they are issued.'}
        </SectionEmptyState>
      ) : (
        <>
          <Table className={tableClass}>
            <TableHeader className="border-t-0 bg-transparent">
              <TableRow className="hover:bg-transparent">
                <TableHead>Date</TableHead>
                <TableHead>Invoice</TableHead>
                <TableHead className="text-right">Total</TableHead>
                {hasMinimum && <TableHead className="text-right">Shortfall</TableHead>}
                {anyCredit && <TableHead className="text-right">Paid with credit</TableHead>}
                <TableHead className="text-right">
                  {chargeAutomatically ? 'Charged' : 'Billed'}
                </TableHead>
                {/* Refresh sits at the header row's right end, with the table it reloads. */}
                <TableHead>
                  <span className="flex items-center justify-between gap-2">
                    Status
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={() => query.refetch()}
                      disabled={query.isFetching}
                      className="-mr-1.5 size-6 p-0 text-muted-foreground hover:text-foreground"
                      title="Refresh invoices"
                      aria-label="Refresh invoices"
                    >
                      <RefreshCw className={`size-3.5 ${query.isFetching ? 'animate-spin' : ''}`} />
                    </Button>
                  </span>
                </TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {invoices.map(invoice => {
                const money = (minor: bigint) => formatCurrency(minor, invoice.currency)
                return (
                  <TableRow key={invoice.id} className="hover:bg-foreground/[0.04]">
                    <TableCell className="text-muted-foreground">
                      {formatDateOnly(invoice.invoiceDate)}
                    </TableCell>
                    <TableCell>
                      <Link
                        to={`${basePath}/invoices/${invoice.id}`}
                        className="font-medium text-foreground hover:underline"
                      >
                        {invoice.consolidatedIntoInvoiceId
                          ? `Merged into ${invoice.consolidatedIntoInvoiceNumber ?? 'consolidated invoice'}`
                          : invoice.invoiceNumber}
                      </Link>
                    </TableCell>
                    <TableCell className="text-right tabular-nums">
                      {money(invoice.total)}
                    </TableCell>
                    {hasMinimum && (
                      <TableCell className="text-right tabular-nums text-muted-foreground">
                        {invoice.minimumShortfall > 0n ? money(invoice.minimumShortfall) : '—'}
                      </TableCell>
                    )}
                    {anyCredit && (
                      <TableCell className="text-right tabular-nums text-muted-foreground">
                        {invoice.appliedCredits > 0n ? `−${money(invoice.appliedCredits)}` : '—'}
                      </TableCell>
                    )}
                    <TableCell className="text-right tabular-nums">
                      <AfterCredit invoice={invoice} now={now} />
                    </TableCell>
                    <TableCell>
                      <InvoiceStateBadge invoice={invoice} now={now} />
                    </TableCell>
                  </TableRow>
                )
              })}
            </TableBody>
          </Table>
          {totalItems > invoices.length && (
            // More than fit: load the next few, as before.
            <div className="flex h-10 items-center justify-between border-t border-border pl-6 pr-2 text-xs text-muted-foreground">
              <span>
                {invoices.length} of {totalItems} invoices
              </span>
              <Button
                variant="ghost"
                size="sm"
                disabled={query.isFetching}
                onClick={() => setLimit(limit + PAGE_SIZE)}
              >
                Show more
              </Button>
            </div>
          )}
        </>
      )}
    </ContainedTableSection>
  )
}
