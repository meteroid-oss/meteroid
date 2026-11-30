import { Button, Popover, PopoverContent, PopoverTrigger } from '@md/ui'
import { AlertTriangleIcon, XIcon } from 'lucide-react'
import { useState } from 'react'

import { FilterEditor } from './FilterEditor'
import { FilterPanel } from './FilterPanel'
import { formatDay } from './FilterValueInput'
import { OPTION_WIDGETS, OptionSummary, OptionWidget } from './OptionPicker'
import { AppFilter, OP_LABELS, VALUELESS_OPS, carryValues } from './filterTypes'
import { ResolvedField } from './useFilterFields'

interface Props {
  filter: AppFilter
  field?: ResolvedField
  /** Whether field definitions have loaded (an unknown field is only "unavailable" once they have). */
  loaded?: boolean
  onChange: (filter: AppFilter) => void
  onRemove: () => void
}

/** Summarise the selected values for the chip label. */
function valueSummary(filter: AppFilter, field?: ResolvedField): string {
  if (VALUELESS_OPS.has(filter.op)) return ''
  const labelOf = (v: string) =>
    field?.widget === 'date' ? formatDay(v) : (field?.options?.find(o => o.value === v)?.label ?? v)
  if (filter.op === 'between') return filter.values.map(labelOf).join(' – ')
  return filter.values.map(labelOf).join(', ')
}

/** A single active filter, shown as an editable + removable chip. */
export const FilterChip = ({ filter, field, loaded, onChange, onRemove }: Props) => {
  const [open, setOpen] = useState(false)
  const label = field?.label ?? filter.field.replace(/^cp:/, '')
  const summary = valueSummary(filter, field)
  // Field removed (e.g. archived custom property) or operator no longer allowed: the filter is
  // skipped by the request (see useRequestFilters) — show why, and let the user remove it.
  const unavailable = !!loaded && (!field || !field.ops.includes(filter.op))

  if (unavailable) {
    return (
      <div
        className="flex h-[26px] items-center rounded-[5px] border-[0.5px] border-dashed border-foreground/25 text-xs text-muted-foreground"
        title="This field is no longer available, so this filter is ignored"
      >
        <span className="flex items-center gap-1 px-2 py-1">
          <AlertTriangleIcon size="12" />
          <span className="line-through">{label}</span>
        </span>
        <button
          type="button"
          className="px-1.5 py-1 hover:text-foreground"
          onClick={onRemove}
          aria-label="Remove filter"
        >
          <XIcon size="12" />
        </button>
      </div>
    )
  }

  return (
    // A raised pill: the field, its operator (quieter) and the value, then a divider and ✕.
    <div className="flex h-[26px] max-w-80 items-center overflow-hidden rounded-[5px] border-[0.5px] border-foreground/15 bg-foreground/[0.05] text-xs">
      <Popover open={open} onOpenChange={setOpen}>
        <PopoverTrigger asChild>
          <button
            className="flex h-full min-w-0 items-center gap-1 px-2 transition-colors hover:bg-foreground/[0.05] focus-visible:outline-none focus-visible:bg-foreground/[0.08]"
            type="button"
          >
            <span className="shrink-0 font-medium text-foreground">{label}</span>
            <span className="shrink-0 text-muted-foreground">{OP_LABELS[filter.op]}</span>
            {field && OPTION_WIDGETS.has(field.widget) && !VALUELESS_OPS.has(filter.op) ? (
              <span className="truncate font-medium text-foreground">
                <OptionSummary widget={field.widget as OptionWidget} values={filter.values} />
              </span>
            ) : (
              summary && <span className="truncate font-medium text-foreground">{summary}</span>
            )}
          </button>
        </PopoverTrigger>
        {field && (
          // The add panel's shell: the field's name, the operator and value, the actions under
          // them. Edits apply as they're made; Done closes, Remove drops the filter.
          <PopoverContent align="start" className="w-72 p-0">
            <FilterPanel
              title={label}
              onSubmit={() => setOpen(false)}
              footer={
                <>
                  <Button
                    type="button"
                    variant="secondary"
                    size="sm"
                    onClick={() => {
                      setOpen(false)
                      onRemove()
                    }}
                  >
                    Remove
                  </Button>
                  <Button type="button" variant="primary" size="sm" onClick={() => setOpen(false)}>
                    Done
                  </Button>
                </>
              }
            >
              <FilterEditor
                field={field}
                op={filter.op}
                values={filter.values}
                onOpChange={op =>
                  onChange({ ...filter, op, values: carryValues(filter.op, op, filter.values) })
                }
                onValuesChange={values => onChange({ ...filter, values })}
              />
            </FilterPanel>
          </PopoverContent>
        )}
      </Popover>
      <button
        type="button"
        className="flex h-full shrink-0 items-center border-l-[0.5px] border-foreground/15 px-1.5 text-muted-foreground transition-colors hover:bg-foreground/[0.05] hover:text-foreground focus-visible:outline-none focus-visible:bg-foreground/[0.08]"
        onClick={onRemove}
        aria-label={`Remove the ${label} filter`}
      >
        <XIcon size="12" />
      </button>
    </div>
  )
}

/**
 * A filter the page was opened with (from a link, e.g. one subscription's invoices) rather than
 * one picked in the Filter menu: the same pill, with only a way to clear it.
 */
export const ContextChip = ({
  label,
  value,
  onRemove,
  removeLabel,
}: {
  label: string
  value?: string
  onRemove: () => void
  removeLabel: string
}) => (
  <div className="flex h-[26px] max-w-80 items-center overflow-hidden rounded-[5px] border-[0.5px] border-foreground/15 bg-foreground/[0.05] text-xs">
    <span className="flex min-w-0 items-center gap-1 px-2">
      <span className="shrink-0 font-medium text-foreground">{label}</span>
      {value && <span className="truncate text-muted-foreground">{value}</span>}
    </span>
    <button
      type="button"
      className="flex h-full shrink-0 items-center border-l-[0.5px] border-foreground/15 px-1.5 text-muted-foreground transition-colors hover:bg-foreground/[0.05] hover:text-foreground focus-visible:outline-none focus-visible:bg-foreground/[0.08]"
      onClick={onRemove}
      aria-label={removeLabel}
    >
      <XIcon size="12" />
    </button>
  </div>
)
