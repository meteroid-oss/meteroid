import { useMutation } from '@connectrpc/connect-query'
import { Tabs, TabsList, TabsTrigger, cn } from '@md/ui'
import { useCallback, useEffect, useState } from 'react'

import { CONTAINER, SEGMENT, SEGMENTED } from '@/features/pricing/lines/editorStyles'
import { useZodForm } from '@/hooks/useZodForm'
import { mapDatev2 } from '@/lib/mapping'
import { schemas } from '@/lib/schemas'
import { formatMajor, percentToRate } from '@/lib/utils/numbers'
import { resizeSvgContent } from '@/pages/tenants/invoice/utils'
import { previewNewInvoiceSvg } from '@/rpc/api/invoices/v1/invoices-InvoicesService_connectquery'
import { formatDateOnly } from '@/utils/date'

import { draftTotals } from './draftTotals'

import type { ReactNode } from 'react'

type CreateInvoiceForm = ReturnType<typeof useZodForm<typeof schemas.invoices.createInvoiceSchema>>

export type RailTab = 'summary' | 'preview'

const Kv = ({
  label,
  value,
  strong = false,
}: {
  label: ReactNode
  value: ReactNode
  strong?: boolean
}) => (
  <div
    className={cn(
      'flex justify-between gap-3 px-3.5 py-2.5 text-[13px] [&+&]:border-t-[0.5px] [&+&]:border-foreground/[0.08]',
      strong && 'font-medium'
    )}
  >
    <span className={cn('whitespace-nowrap', !strong && 'text-muted-foreground')}>{label}</span>
    <span className="text-right tabular-nums">{value}</span>
  </div>
)

const RailMessage = ({ children }: { children: ReactNode }) => (
  <p className={cn(CONTAINER, 'px-4 py-6 text-center text-[13px] text-muted-foreground')}>
    {children}
  </p>
)

/** What the form still needs before there is anything to sum up or preview. */
const missingFor = (values: {
  customerId?: string
  currency?: string
  invoiceDate?: Date
  lines?: unknown[]
}) =>
  !values.customerId
    ? 'Choose the customer and add a line: the invoice’s total and its preview appear here.'
    : !values.currency || !values.invoiceDate
      ? 'Set the currency and the invoice date: the invoice’s total and its preview appear here.'
      : !values.lines?.length
        ? 'Add a line: the invoice’s total and its preview appear here.'
        : undefined

/**
 * The new invoice in figures, estimated as it is typed: the total, then the subtotal, the
 * discount and the tax by rate. The preview has the server's own.
 */
const InvoiceCreateSummary = ({ methods }: { methods: CreateInvoiceForm }) => {
  const lines = methods.watch('lines') ?? []
  const currency = methods.watch('currency') || 'USD'
  const discount = methods.watch('discount') ?? 0
  const taxInclusive = methods.watch('taxInclusive') ?? false
  const dueDate = methods.watch('dueDate')
  const missing = missingFor({
    customerId: methods.watch('customerId'),
    currency: methods.watch('currency'),
    invoiceDate: methods.watch('invoiceDate'),
    lines,
  })
  if (missing) return <RailMessage>{missing}</RailMessage>

  const totals = draftTotals(lines, discount, taxInclusive)
  const included = taxInclusive ? ' included' : ''

  return (
    <>
      <div className="flex flex-col gap-0.5">
        <span className="text-[13px] text-muted-foreground">Total</span>
        <span className="text-[28px] font-medium leading-[34px] tabular-nums">
          {formatMajor(totals.total, currency)}
        </span>
        <span className="text-xs text-faint-foreground">
          {dueDate ? `Due ${formatDateOnly(dueDate.toISOString())} · ` : ''}an estimate; the preview
          has the exact figures
        </span>
      </div>
      <div className={CONTAINER}>
        <Kv
          label={`Subtotal · ${lines.length} ${lines.length === 1 ? 'line' : 'lines'}`}
          value={formatMajor(totals.subtotal, currency)}
        />
        {totals.discount.gt(0) && (
          <Kv label="Discount" value={`-${formatMajor(totals.discount, currency)}`} />
        )}
        {totals.taxes.map(tax => (
          <Kv
            key={tax.rate}
            label={`Tax (${tax.rate}%${included})`}
            value={formatMajor(tax.amount, currency)}
          />
        ))}
        <Kv strong label="Total" value={formatMajor(totals.total, currency)} />
      </div>
    </>
  )
}

/** The document as the customer will get it, rendered by the server from the form as it stands. */
const InvoiceCreatePreview = ({ methods }: { methods: CreateInvoiceForm }) => {
  const watchedCustomerId = methods.watch('customerId')
  const watchedLines = methods.watch('lines')
  const watchedCurrency = methods.watch('currency')
  const watchedInvoiceDate = methods.watch('invoiceDate')
  const watchedDueDate = methods.watch('dueDate')
  const watchedDiscount = methods.watch('discount')
  const watchedTaxInclusive = methods.watch('taxInclusive')
  const watchedPurchaseOrder = methods.watch('purchaseOrder')
  const watchedMemo = methods.watch('memo')
  const watchedReference = methods.watch('reference')

  const [previewSvgs, setPreviewSvgs] = useState<string[]>([])
  const previewInvoiceMutation = useMutation(previewNewInvoiceSvg)

  const generatePreview = useCallback(async () => {
    if (!watchedCustomerId || !watchedCurrency || !watchedInvoiceDate || !watchedLines?.length) {
      setPreviewSvgs([])
      return
    }

    try {
      const response = await previewInvoiceMutation.mutateAsync({
        invoice: {
          customerId: watchedCustomerId,
          invoiceDate: mapDatev2(watchedInvoiceDate),
          dueDate: watchedDueDate ? mapDatev2(watchedDueDate) : undefined,
          currency: watchedCurrency,
          purchaseOrder: methods.getValues('purchaseOrder') || undefined,
          memo: watchedMemo || undefined,
          reference: watchedReference || undefined,
          discount: watchedDiscount ? watchedDiscount.toString() : undefined,
          taxInclusive: watchedTaxInclusive ?? false,
          lineItems: watchedLines?.map(line => ({
            product: line.product,
            startDate: mapDatev2(line.startDate),
            endDate: mapDatev2(line.endDate),
            quantity: line.quantity.toString(),
            unitPrice: line.unitPrice.toString(),
            taxRate: percentToRate(line.taxRate || 0),
          })),
        },
      })

      const svgContents =
        response.svgs.map(svg => {
          const scaledHtml = svg ? resizeSvgContent(svg, 1) : ''

          // Extract just the SVG from the HTML
          const parser = new DOMParser()
          const doc = parser.parseFromString(scaledHtml, 'text/html')
          const svgElement = doc.querySelector('svg')
          return svgElement?.outerHTML || ''
        }) ?? []

      setPreviewSvgs(svgContents || [])
    } catch (error) {
      setPreviewSvgs([])
    }
  }, [
    watchedCustomerId,
    watchedLines,
    watchedDiscount,
    watchedTaxInclusive,
    watchedCurrency,
    watchedInvoiceDate,
    watchedDueDate,
    watchedPurchaseOrder,
    watchedMemo,
    watchedReference,
  ])

  useEffect(() => {
    const timeoutId = setTimeout(generatePreview, 500)
    return () => clearTimeout(timeoutId)
  }, [generatePreview])

  const missing = missingFor({
    customerId: watchedCustomerId,
    currency: watchedCurrency,
    invoiceDate: watchedInvoiceDate,
    lines: watchedLines,
  })
  if (missing) return <RailMessage>{missing}</RailMessage>

  if (previewInvoiceMutation.isPending && previewSvgs.length === 0) {
    return <RailMessage>Generating preview…</RailMessage>
  }

  return (
    <div
      className={cn(
        'flex flex-col items-center gap-4 transition-opacity',
        previewInvoiceMutation.isPending && 'opacity-60'
      )}
      aria-busy={previewInvoiceMutation.isPending}
    >
      {previewSvgs.map((svgContent, i) => (
        <div
          className="w-full bg-white shadow-[0_0_0.5px_rgba(0,0,0,0.18),0_12px_24px_rgba(0,0,0,0.08)] [&>svg]:h-auto [&>svg]:w-full"
          key={`svg-${i}`}
          dangerouslySetInnerHTML={{ __html: svgContent }}
        />
      ))}
    </div>
  )
}

/** The editor's side pane: the invoice's figures, or its document as it stands, live. */
export const InvoiceCreateRail = ({
  methods,
  tab,
  onTabChange,
}: {
  methods: CreateInvoiceForm
  tab: RailTab
  onTabChange: (tab: RailTab) => void
}) => (
  <>
    <Tabs value={tab} onValueChange={value => onTabChange(value as RailTab)}>
      <TabsList className={cn(SEGMENTED, 'w-full [&>button]:flex-1')}>
        <TabsTrigger value="summary" className={SEGMENT}>
          Summary
        </TabsTrigger>
        <TabsTrigger value="preview" className={SEGMENT}>
          Preview
        </TabsTrigger>
      </TabsList>
    </Tabs>
    {tab === 'summary' && <InvoiceCreateSummary methods={methods} />}
    {/* Kept mounted on Summary, so the preview is ready when its tab is opened. */}
    <div className={cn('flex flex-col gap-5', tab !== 'preview' && 'hidden')}>
      <InvoiceCreatePreview methods={methods} />
    </div>
  </>
)
