import {
  DatePicker,
  GenericFormField,
  Label,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@md/ui'
import { addDays, format, isSameDay } from 'date-fns'
import { useState } from 'react'
import { useFormContext } from 'react-hook-form'

import { FIELD_LABEL } from '@/components/form/fieldStyles'
import { CustomerSelect } from '@/features/customers/CustomerSelect'
import { SubscribablePlanVersionSelect } from '@/features/plans/SubscribablePlanVersionSelect'
import { EditorSection } from '@/features/quotes/editor/EditorSection'
import { optionLabel } from '@/features/quotes/editor/quoteLabels'
import { OptionSelect } from '@/features/subscriptions/pricecomponents/OptionSelect'
import { useBasePath } from '@/hooks/useBasePath'
import { useCustomerOrDefaultCalendar } from '@/hooks/useCustomerCalendar'
import { customerTodayDate } from '@/lib/utils/customerDay'

import type { QuoteFormValues } from '@/features/quotes/editor/quoteFormSchema'
import type { PlanOption } from '@/rpc/api/plans/v1/models_pb'

/** The usual windows for a quote to stay open: one to twelve weeks from the customer's today. */
const EXPIRY_DAYS = [7, 14, 30, 60, 90]

const expiryPresets = (today: Date) =>
  EXPIRY_DAYS.map(days => ({ label: `In ${days} days`, date: addDays(today, days) }))

interface DetailsSectionProps {
  /** The plan's currency, which prices the quote: shown under the plan once chosen. */
  currency?: string
  /** Customer, number and expiry; a template has none, only its plan. */
  dealFields?: boolean
  /** A new quote without its customer yet: only that field, the rest follows once chosen. */
  customerOnly?: boolean
  planOptions: PlanOption[]
  planOption?: PlanOption
  /** The options are the plan's cadences: picked as one. */
  optionsByCadence?: boolean
  onOptionChange: (handle: string) => void
}

/** What the quote is: for whom, under which number until when, and on which plan. */
export const DetailsSection = ({
  currency: _currency,
  dealFields = true,
  customerOnly = false,
  planOptions,
  planOption,
  optionsByCadence = false,
  onOptionChange,
}: DetailsSectionProps) => {
  const { control } = useFormContext<QuoteFormValues>()
  const basePath = useBasePath()

  return (
    <EditorSection id="quote-details" title={dealFields ? undefined : 'Plan'}>
      <div className="grid grid-cols-1 gap-4">
        {dealFields && (
          <GenericFormField
            control={control}
            layout="vertical"
            label="Customer"
            name="customer_id"

            render={({ field }) => (
              <CustomerSelect
                value={field.value}
                onChange={field.onChange}
                variant="card"
                placeholder="Select a customer…"
              />
            )}
          />
        )}

        {!customerOnly && (
          <>
            <GenericFormField
              control={control}
              name="plan_version_id"
              label="Plan"
              layout="vertical"

              render={({ field }) => (
                <SubscribablePlanVersionSelect
                  value={field.value}
                  onChange={field.onChange}
                  triggerClassName="w-full"
                  placeholder="Select a plan…"
                  createPlanHref={`${basePath}/plans/add-plan`}
                />
              )}
            />
            {planOptions.length > 1 && (
              <div className="flex flex-col gap-2">
                <Label className={FIELD_LABEL}>{optionLabel(optionsByCadence)}</Label>
                <OptionSelect
                  options={planOptions}
                  value={planOption}
                  onChange={onOptionChange}
                  className="w-full"
                />
              </div>
            )}
          </>
        )}
      </div>
    </EditorSection>
  )
}

/**
 * Until when the quote can be signed, as a select: none, in so many days from today, or a date
 * picked (shown among the choices once set).
 */
export const ExpiryField = () => {
  const { control, watch } = useFormContext<QuoteFormValues>()
  const [picking, setPicking] = useState(false)
  const { timeZone } = useCustomerOrDefaultCalendar(watch('customer_id') || undefined)
  const presets = expiryPresets(customerTodayDate(timeZone))
  return (
    <GenericFormField
      control={control}
      name="expires_at"
      render={({ field }) => {
        const value: Date | undefined = field.value
        const preset = value ? presets.find(p => isSameDay(p.date, value)) : undefined
        const current = !value ? 'none' : preset ? preset.label : 'date'
        return (
          <div className="flex flex-col gap-2">
            <Select
              value={current}
              onValueChange={next => {
                if (next === 'none') field.onChange(undefined)
                else if (next === 'pick') setPicking(true)
                else if (next !== 'date') field.onChange(presets.find(p => p.label === next)?.date)
              }}
            >
              <SelectTrigger aria-label="Expires">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="none">No expiry</SelectItem>
                {presets.map(p => (
                  <SelectItem key={p.label} value={p.label}>
                    {p.label}
                  </SelectItem>
                ))}
                {value && !preset && (
                  <SelectItem value="date">On {format(value, 'MMM d, yyyy')}</SelectItem>
                )}
                <SelectItem value="pick">On a date…</SelectItem>
              </SelectContent>
            </Select>
            {picking && (
              <DatePicker
                mode="single"
                captionLayout="dropdown"
                className="w-full"
                placeholder="Pick a date"
                date={value}
                onSelect={date => {
                  field.onChange(date)
                  setPicking(false)
                }}
              />
            )}
          </div>
        )
      }}
    />
  )
}
