import {
  Button,
  Input,
  Label,
  SidePanel,
  SidePanelBody,
  SidePanelCancel,
  SidePanelFooter,
  SidePanelHeader,
  SidePanelSection,
} from '@md/ui'
import { useEffect, useState } from 'react'

import { UncontrolledPriceInput } from '@/components/form/PriceInput'
import { FIELD_LABEL } from '@/components/form/fieldStyles'
import { DatePickerWithRange } from '@/features/dashboard/DateRangePicker'
import { addDaysToDay, customerToday } from '@/lib/utils/customerDay'
import { dayToPickerDate } from '@/lib/utils/date'
import { formatMajor } from '@/lib/utils/numbers'

import { lineAmount } from './draftTotals'

import type { InvoiceLineSchema } from '@/lib/schemas/invoices'
import type { ReactNode } from 'react'

/** A new line: one unit at 1.00, for the customer's today to tomorrow, at 20% tax. */
export const newInvoiceLine = (timeZone?: string): InvoiceLineSchema => {
  const today = customerToday(timeZone)
  return {
    product: '',
    startDate: dayToPickerDate(today),
    endDate: dayToPickerDate(addDaysToDay(today, 1)),
    quantity: 1.0,
    unitPrice: 1.0,
    taxRate: 20.0,
  }
}

const Field = ({
  label,
  htmlFor,
  children,
}: {
  label: string
  htmlFor?: string
  children: ReactNode
}) => (
  <div className="flex flex-col gap-1.5">
    <Label htmlFor={htmlFor} className={FIELD_LABEL}>
      {label}
    </Label>
    {children}
  </div>
)

/**
 * A line of the new invoice, added or edited: what it is, the period it covers, how many at
 * what price, and its tax rate. The line's amount shows as it is typed.
 */
export const LineItemDialog = ({
  open,
  onClose,
  onSave,
  currency,
  taxInclusive,
  timeZone,
  initial,
}: {
  open: boolean
  onClose: () => void
  onSave: (item: InvoiceLineSchema) => void
  currency: string
  taxInclusive: boolean
  /** The customer's, whose today a new line starts on. */
  timeZone?: string
  /** The line edited; a new line when left out. */
  initial?: InvoiceLineSchema
}) => {
  const [formData, setFormData] = useState<InvoiceLineSchema>(
    () => initial ?? newInvoiceLine(timeZone)
  )
  // What this opening started from, to ask before closing over changes.
  const [start, setStart] = useState(formData)

  // Each opening starts from the line edited, or from a fresh one.
  useEffect(() => {
    if (!open) return
    const line = initial ?? newInvoiceLine(timeZone)
    setFormData(line)
    setStart(line)
  }, [open, initial, timeZone])
  const dirty = JSON.stringify(formData) !== JSON.stringify(start)

  const handleSubmit = () => {
    if (formData.product.trim()) {
      onSave(formData)
      onClose()
    }
  }

  const handleDateRangeChange = (dateRange: { from?: Date; to?: Date } | undefined) => {
    const newStartDate = dateRange?.from || new Date()
    let newEndDate = dateRange?.to || new Date()

    if (newEndDate <= newStartDate) {
      newEndDate = new Date(newStartDate)
      newEndDate.setDate(newEndDate.getDate() + 1)
    }

    setFormData(prev => ({
      ...prev,
      startDate: newStartDate,
      endDate: newEndDate,
    }))
  }

  return (
    <SidePanel open={open} onOpenChange={next => !next && onClose()} size="md" dirty={dirty}>
      <form
        className="flex min-h-0 w-full flex-1 flex-col"
        onSubmit={e => {
          // A form of its own, inside the page's form: Enter adds the line, not the invoice.
          e.preventDefault()
          e.stopPropagation()
          handleSubmit()
        }}
      >
        <SidePanelHeader title={initial ? 'Edit line' : 'Add line'} />
        <SidePanelBody>
          <SidePanelSection>
            <Field label="Product" htmlFor="invoice-line-product">
              <Input
                id="invoice-line-product"
                placeholder="Product name"
                value={formData.product}
                onChange={e => setFormData(prev => ({ ...prev, product: e.target.value }))}
                autoComplete="off"
                autoFocus
              />
            </Field>
            <Field label="Period">
              <DatePickerWithRange
                range={{ from: formData.startDate, to: formData.endDate }}
                setRange={range => handleDateRangeChange(range)}
              />
            </Field>
            <div className="grid grid-cols-2 gap-3">
              <Field label="Quantity" htmlFor="invoice-line-quantity">
                <Input
                  id="invoice-line-quantity"
                  type="number"
                  step="0.01"
                  min="0.01"
                  value={formData.quantity}
                  onChange={e =>
                    setFormData(prev => ({ ...prev, quantity: Number(e.target.value) || 0.0 }))
                  }
                  autoComplete="off"
                />
              </Field>
              <Field label="Unit price" htmlFor="invoice-line-price">
                <UncontrolledPriceInput
                  id="invoice-line-price"
                  currency={currency}
                  showCurrency={false}
                  precision={8}
                  value={formData.unitPrice}
                  onChange={e =>
                    setFormData(prev => ({ ...prev, unitPrice: Number(e.target.value) || 0.0 }))
                  }
                  autoComplete="off"
                />
              </Field>
            </div>
            <Field label="Tax rate (%)" htmlFor="invoice-line-tax">
              <Input
                id="invoice-line-tax"
                type="number"
                step="0.01"
                min="0"
                max="100"
                value={formData.taxRate}
                onChange={e =>
                  setFormData(prev => ({ ...prev, taxRate: Number(e.target.value) || 0 }))
                }
                autoComplete="off"
              />
            </Field>
            <div className="flex items-baseline justify-between gap-3 rounded-md border-[0.5px] border-foreground/[0.092] bg-inset px-3.5 py-2.5 text-[13px]">
              <span className="text-muted-foreground">
                Amount ({taxInclusive ? 'incl. tax' : 'excl. tax'})
              </span>
              <span className="font-medium tabular-nums">
                {formatMajor(lineAmount(formData), currency || 'USD')}
              </span>
            </div>
          </SidePanelSection>
        </SidePanelBody>
        <SidePanelFooter>
          <SidePanelCancel />
          <Button
            type="submit"
            variant="primary"
            size="sm"
            data-panel-primary
            disabled={!formData.product.trim() || (!!initial && !dirty)}
          >
            {initial ? 'Save changes' : 'Add line'}
          </Button>
        </SidePanelFooter>
      </form>
    </SidePanel>
  )
}
