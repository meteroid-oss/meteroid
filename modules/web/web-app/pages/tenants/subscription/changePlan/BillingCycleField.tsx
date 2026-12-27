import {
  DatePicker,
  Label,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@md/ui'
import { addDays, format, isValid, parse, startOfToday } from 'date-fns'

import { BillingCycleAlignment } from '@/rpc/api/shared/v1/shared_pb'

import type { PlanChangeBillingCycleSchema } from '@/rpc/api/subscriptions/v1/subscriptions_pb'
import type { MessageInitShape } from '@bufbuild/protobuf'

const DAY = 'yyyy-MM-dd'

/** What an immediate change asks of the billing cycle; `default` asks nothing. */
export type BillingCycleChoice =
  | { kind: 'default' }
  | { kind: 'alignment'; alignment: BillingCycleAlignment }
  | { kind: 'date'; date?: string }

export const DEFAULT_BILLING_CYCLE: BillingCycleChoice = { kind: 'default' }

/** The request's `billing_cycle`; undefined asks nothing, as a date not picked yet. */
export const billingCycleRequest = (
  choice: BillingCycleChoice
): MessageInitShape<typeof PlanChangeBillingCycleSchema> | undefined => {
  switch (choice.kind) {
    case 'default':
      return undefined
    case 'alignment':
      return { billingCycle: { case: 'alignment', value: choice.alignment } }
    case 'date':
      return choice.date ? { billingCycle: { case: 'date', value: choice.date } } : undefined
  }
}

/** A date asked for but not picked: the change can't be confirmed yet. */
export const billingCycleIncomplete = (choice: BillingCycleChoice) =>
  choice.kind === 'date' && !choice.date

const OPTIONS = [
  {
    value: 'unchanged',
    label: 'Unchanged',
    hint: 'Partial period to the usual billing day',
  },
  {
    value: 'plan_change_date',
    label: 'Plan change date',
    hint: 'Full period from the change',
  },
  {
    value: 'start_of_month',
    label: 'Start of month',
    hint: 'Partial period to the next 1st',
  },
  {
    value: 'date',
    label: 'Specific date…',
    hint: 'Partial period to that date',
  },
] as const

type OptionValue = (typeof OPTIONS)[number]['value']

const alignmentValue = (alignment: BillingCycleAlignment): OptionValue => {
  switch (alignment) {
    case BillingCycleAlignment.PLAN_CHANGE_DATE:
      return 'plan_change_date'
    case BillingCycleAlignment.START_OF_MONTH:
      return 'start_of_month'
    default:
      return 'unchanged'
  }
}

/** The option shown for `choice`; the default shows as the option it applies, unknown before the preview. */
const valueOf = (
  choice: BillingCycleChoice,
  defaultAlignment: BillingCycleAlignment | undefined
): OptionValue | undefined => {
  switch (choice.kind) {
    case 'default':
      return defaultAlignment === undefined ? undefined : alignmentValue(defaultAlignment)
    case 'date':
      return 'date'
    case 'alignment':
      return alignmentValue(choice.alignment)
  }
}

const choiceOf = (value: OptionValue): BillingCycleChoice => {
  switch (value) {
    case 'date':
      return { kind: 'date' }
    case 'unchanged':
      return { kind: 'alignment', alignment: BillingCycleAlignment.UNCHANGED }
    case 'plan_change_date':
      return { kind: 'alignment', alignment: BillingCycleAlignment.PLAN_CHANGE_DATE }
    case 'start_of_month':
      return { kind: 'alignment', alignment: BillingCycleAlignment.START_OF_MONTH }
  }
}

const parseDay = (value: string | undefined) => {
  if (!value) return undefined
  const day = parse(value, DAY, new Date())
  return isValid(day) ? day : undefined
}

export const BillingCycleField = ({
  value,
  defaultAlignment,
  onChange,
  error,
}: {
  value: BillingCycleChoice
  /** What the account setting does to this change, as the preview says; unknown before it. */
  defaultAlignment?: BillingCycleAlignment
  onChange: (value: BillingCycleChoice) => void
  /** Why the server refused the choice, shown under it. */
  error?: string
}) => {
  const defaultValue = defaultAlignment === undefined ? undefined : alignmentValue(defaultAlignment)
  const selected = OPTIONS.find(option => option.value === valueOf(value, defaultAlignment))
  // Picking the default's option asks nothing, so the account setting decides as it would.
  const choose = (picked: OptionValue) =>
    onChange(picked === defaultValue ? DEFAULT_BILLING_CYCLE : choiceOf(picked))
  return (
    <div className="space-y-2">
      <Label htmlFor="billing-cycle" className="text-sm font-medium">
        Billing cycle
      </Label>
      <div className="flex flex-wrap items-center gap-2">
        <Select
          value={selected?.value ?? ''}
          disabled={!selected}
          onValueChange={v => choose(v as OptionValue)}
        >
          <SelectTrigger id="billing-cycle" className="w-[280px]">
            <SelectValue placeholder="Loading…">
              {selected && (
                <OptionLabel label={selected.label} isDefault={selected.value === defaultValue} />
              )}
            </SelectValue>
          </SelectTrigger>
          <SelectContent className="w-[320px]">
            {OPTIONS.map(option => (
              <SelectItem key={option.value} value={option.value}>
                <div className="flex flex-col gap-0.5 py-0.5">
                  <span className="text-[13px] font-medium">
                    <OptionLabel label={option.label} isDefault={option.value === defaultValue} />
                  </span>
                  <span className="text-xs text-muted-foreground">{option.hint}</span>
                </div>
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        {value.kind === 'date' && (
          <DatePicker
            mode="single"
            captionLayout="dropdown"
            date={parseDay(value.date)}
            onSelect={date =>
              onChange({ kind: 'date', date: date ? format(date, DAY) : undefined })
            }
            placeholder="Pick a date"
            className="w-[180px]"
            aria-label="First day of the new billing cycle"
            disabled={{ before: addDays(startOfToday(), 1) }}
          />
        )}
      </div>
      {error && <p className="text-xs text-destructive">{error}</p>}
    </div>
  )
}

const OptionLabel = ({ label, isDefault }: { label: string; isDefault: boolean }) => (
  <>
    {label}
    {isDefault && <span className="text-muted-foreground"> · default</span>}
  </>
)
