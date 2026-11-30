import { Input, cn } from '@md/ui'

/**
 * A count typed in a table's Quantity column, always in the same place: the field at the cell's
 * start, a fixed width, its unit after it ("seats", "est."). Seats, usage estimates and the like
 * line up row under row whatever they count.
 */
export const QuantityField = ({
  value,
  onChange,
  unit,
  label,
  placeholder,
  invalid,
}: {
  value: string | number | undefined
  onChange: (value: string) => void
  /** After the field: what it counts, or "est." for an estimate. */
  unit: string
  /** The field's accessible name. */
  label: string
  placeholder?: string
  invalid?: boolean
}) => (
  <div className="flex items-center gap-1.5">
    <Input
      type="number"
      min="0"
      value={value ?? ''}
      onChange={e => onChange(e.target.value)}
      placeholder={placeholder}
      aria-label={label}
      aria-invalid={invalid}
      className={cn('h-7 w-20 px-2 text-sm tabular-nums', invalid && 'border-warning')}
    />
    <span className="w-9 shrink-0 truncate text-xs text-muted-foreground">{unit}</span>
  </div>
)
