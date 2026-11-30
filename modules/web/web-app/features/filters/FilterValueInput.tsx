import { DatePicker, Input } from '@md/ui'
import { cn } from '@ui/lib'
import { format, isValid, parse } from 'date-fns'

import { FilterChecklist } from './FilterChecklist'
import { OPTION_WIDGETS, OptionPicker, OptionWidget } from './OptionPicker'
import { FilterOp, MULTI_VALUE_OPS, VALUELESS_OPS } from './filterTypes'
import { ResolvedField } from './useFilterFields'

interface Props {
  field: ResolvedField
  op: FilterOp
  values: string[]
  onChange: (values: string[]) => void
  autoFocus?: boolean
}

// A date filter's value as the request sends it: the calendar day, `yyyy-MM-dd`.
const DAY = 'yyyy-MM-dd'

/** A filter value's day, or none for an empty or malformed one. */
export const parseDay = (value: string | undefined): Date | undefined => {
  if (!value) return undefined
  const date = parse(value, DAY, new Date())
  return isValid(date) ? date : undefined
}

/** A day as a chip reads it ("Nov 30, 2026"); the raw value when it isn't one. */
export const formatDay = (value: string) => {
  const date = parseDay(value)
  return date ? format(date, 'MMM d, yyyy') : value
}

// A native field that stays (date and time) follows the theme: its icon and picker light or dark.
const NATIVE_THEMED = '[color-scheme:light] dark:[color-scheme:dark]'

const inputType = (widget: ResolvedField['widget']): string => {
  switch (widget) {
    case 'number':
    case 'money':
      return 'number'
    case 'datetime':
      return 'datetime-local'
    default:
      return 'text'
  }
}

/** The app's date picker for one bound, sending the day as the request expects it. */
const DayField = ({
  value,
  onChange,
  placeholder,
  label,
}: {
  value: string | undefined
  onChange: (value: string) => void
  placeholder: string
  label: string
}) => (
  <DatePicker
    mode="single"
    captionLayout="dropdown"
    date={parseDay(value)}
    onSelect={date => onChange(date ? format(date, DAY) : '')}
    placeholder={placeholder}
    aria-label={label}
  />
)

/** Type-aware value editor for a single filter. Renders nothing for valueless operators. */
export const FilterValueInput = ({ field, op, values, onChange, autoFocus }: Props) => {
  if (VALUELESS_OPS.has(op)) return null

  // List-backed values (country, currency, plan, customer, member): a searchable checklist.
  if (OPTION_WIDGETS.has(field.widget)) {
    return (
      <OptionPicker
        widget={field.widget as OptionWidget}
        values={values}
        multi={op === 'in'}
        onChange={onChange}
      />
    )
  }

  // A fixed set of options, right in the panel: checkboxes for several, radios for one.
  if (field.widget === 'select') {
    return (
      <FilterChecklist
        label={field.label}
        options={field.options ?? []}
        values={values}
        multi={op === 'in' || op === 'contains'}
        onChange={onChange}
        autoFocus={autoFocus}
      />
    )
  }

  const isBetween = op === 'between'
  const isMulti = MULTI_VALUE_OPS.has(op)

  // Days: the app's date picker, one per bound.
  if (field.widget === 'date') {
    if (isBetween) {
      return (
        <div className="flex flex-col gap-1.5">
          <DayField
            value={values[0]}
            onChange={v => onChange([v, values[1] ?? ''])}
            placeholder="From"
            label={`${field.label} from`}
          />
          <DayField
            value={values[1]}
            onChange={v => onChange([values[0] ?? '', v])}
            placeholder="To"
            label={`${field.label} to`}
          />
        </div>
      )
    }
    return (
      <DayField
        value={values[0]}
        onChange={v => onChange(v ? [v] : [])}
        placeholder="Pick a date"
        label={field.label}
      />
    )
  }

  const themed = field.widget === 'datetime' && NATIVE_THEMED

  // Range: two bounds.
  if (isBetween) {
    return (
      <div className="flex items-center gap-2">
        <Input
          type={inputType(field.widget)}
          className={cn(themed)}
          autoFocus={autoFocus}
          value={values[0] ?? ''}
          onChange={e => onChange([e.target.value, values[1] ?? ''])}
          aria-label={`${field.label} from`}
        />
        <span className="shrink-0 text-xs text-muted-foreground">and</span>
        <Input
          type={inputType(field.widget)}
          className={cn(themed)}
          value={values[1] ?? ''}
          onChange={e => onChange([values[0] ?? '', e.target.value])}
          aria-label={`${field.label} to`}
        />
      </div>
    )
  }

  // `in` over free text/number: comma-separated tokens.
  if (isMulti) {
    return (
      <Input
        autoFocus={autoFocus}
        placeholder="value, value, …"
        value={values.join(', ')}
        aria-label={field.label}
        onChange={e =>
          onChange(
            e.target.value
              .split(',')
              .map(s => s.trim())
              .filter(Boolean)
          )
        }
      />
    )
  }

  // Single value.
  return (
    <Input
      type={inputType(field.widget)}
      className={cn(themed)}
      autoFocus={autoFocus}
      value={values[0] ?? ''}
      aria-label={field.label}
      onChange={e => onChange(e.target.value === '' ? [] : [e.target.value])}
    />
  )
}

/** Whether the values make a filter that can be applied: one for most, both bounds for between. */
export const hasValidValues = (op: FilterOp, values: string[]) => {
  if (VALUELESS_OPS.has(op)) return true
  if (op === 'between') return values.length === 2 && values.every(v => v.trim() !== '')
  return values.some(v => v.trim() !== '')
}
