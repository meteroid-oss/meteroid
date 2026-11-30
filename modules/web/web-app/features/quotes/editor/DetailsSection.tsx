import { DatePicker, GenericFormField, Input, Label } from '@md/ui'
import { addDays, startOfDay } from 'date-fns'
import { useFormContext, useWatch } from 'react-hook-form'

import { FIELD_LABEL } from '@/components/form/fieldStyles'
import { CustomerSelect } from '@/features/customers/CustomerSelect'
import { SubscribablePlanVersionSelect } from '@/features/plans/SubscribablePlanVersionSelect'
import { EditorSection } from '@/features/quotes/editor/EditorSection'
import { optionLabel } from '@/features/quotes/editor/quoteLabels'
import { OptionSelect } from '@/features/subscriptions/pricecomponents/OptionSelect'
import { useBasePath } from '@/hooks/useBasePath'

import type { QuoteFormValues } from '@/features/quotes/editor/quoteFormSchema'
import type { PlanOption } from '@/rpc/api/plans/v1/models_pb'

/** The usual windows for a quote to stay open: from one to twelve weeks, from today. */
const EXPIRY_DAYS = [7, 14, 30, 60, 90]

const expiryPresets = () => {
  const today = startOfDay(new Date())
  return EXPIRY_DAYS.map(days => ({ label: `In ${days} days`, date: addDays(today, days) }))
}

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
  currency,
  dealFields = true,
  customerOnly = false,
  planOptions,
  planOption,
  optionsByCadence = false,
  onOptionChange,
}: DetailsSectionProps) => {
  const { control } = useFormContext<QuoteFormValues>()
  const basePath = useBasePath()
  const quoteNumber = useWatch({ control, name: 'quote_number' })

  return (
    <EditorSection id="quote-details" title={dealFields ? 'Quote details' : 'Plan'}>
      <div className="grid grid-cols-1 gap-4 @md:grid-cols-2">
        {dealFields && (
          <GenericFormField
            control={control}
            layout="vertical"
            label="Customer"
            name="customer_id"
            containerClassName="@md:col-span-2"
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
            {dealFields && (
              <>
                {/* Numbered by the server, in sequence, when saved: shown, not typed. Out of the
                    form's own disabled state, which would drop a saved quote's number. */}
                <div className="space-y-1">
                  <Label htmlFor="quoteNumber" className={FIELD_LABEL}>
                    Quote number
                  </Label>
                  <Input
                    id="quoteNumber"
                    disabled
                    value={quoteNumber ?? ''}
                    placeholder="Assigned when saved"
                  />
                </div>
                <GenericFormField
                  control={control}
                  layout="vertical"
                  label="Expires on"
                  name="expires_at"
                  render={({ field }) => (
                    <DatePicker
                      mode="single"
                      captionLayout="dropdown"
                      placeholder="No expiry"
                      date={field.value}
                      onSelect={field.onChange}
                      presets={expiryPresets()}
                      clearable
                    />
                  )}
                />
              </>
            )}
            <GenericFormField
              control={control}
              name="plan_version_id"
              label="Plan"
              layout="vertical"
              containerClassName="@md:col-span-2"
              description={currency ? `Priced in ${currency}` : undefined}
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
              <div className="flex flex-col gap-2 @md:col-span-2">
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
