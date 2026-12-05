import {
  Button,
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  Popover,
  PopoverContent,
  PopoverTrigger,
  cn,
} from '@md/ui'
import { useState } from 'react'

import { FilterIcon } from '@/components/icons/AppIcons'

import { FilterEditor } from './FilterEditor'
import { FilterPanel } from './FilterPanel'
import { hasValidValues } from './FilterValueInput'
import { AppFilter, FilterOp, carryValues } from './filterTypes'
import { ResolvedField } from './useFilterFields'

interface Props {
  fields: ResolvedField[]
  onAdd: (filter: AppFilter) => void
  /** The Filter button's own look, e.g. outlined beside a page's other controls. */
  triggerClassName?: string
}

/** "＋ Filter" entry point: pick a property, then an operator + value, then add. */
export const AddFilterPopover = ({ fields, onAdd, triggerClassName }: Props) => {
  const [open, setOpen] = useState(false)
  const [picked, setPicked] = useState<ResolvedField | null>(null)
  const [op, setOp] = useState<FilterOp>('equals')
  const [values, setValues] = useState<string[]>([])

  const reset = () => {
    setPicked(null)
    setOp('equals')
    setValues([])
  }

  const choose = (field: ResolvedField) => {
    setPicked(field)
    setOp(field.ops[0])
    setValues(field.startValues ?? [])
  }

  const canApply = Boolean(picked) && hasValidValues(op, values)

  const apply = () => {
    if (!picked || !canApply) return
    onAdd({ field: picked.field, op, values })
    reset()
    setOpen(false)
  }

  // In the order the fields come: a page's own fields first, then the entity's.
  const groups = Array.from(new Set(fields.map(f => f.group)))

  return (
    <Popover
      open={open}
      onOpenChange={o => {
        setOpen(o)
        if (!o) reset()
      }}
    >
      <PopoverTrigger asChild>
        <Button
          variant="ghost"
          size="content"
          className={cn(
            'h-[30px] gap-2 rounded-[4px] px-2 text-[13px] font-normal text-foreground [&_svg]:text-faint-foreground',
            triggerClassName
          )}
        >
          <FilterIcon />
          <span>Filter</span>
        </Button>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-72 p-0">
        {!picked ? (
          <Command>
            <CommandInput placeholder="Filter by…" />
            <CommandList>
              <CommandEmpty>No property found.</CommandEmpty>
              {groups.map(group => {
                const groupFields = fields.filter(f => f.group === group)
                if (groupFields.length === 0) return null
                return (
                  <CommandGroup key={group} heading={group}>
                    {groupFields.map(f => (
                      <CommandItem key={f.field} value={f.label} onSelect={() => choose(f)}>
                        {f.label}
                      </CommandItem>
                    ))}
                  </CommandGroup>
                )
              })}
            </CommandList>
          </Command>
        ) : (
          <FilterPanel
            title={picked.label}
            onSubmit={apply}
            footer={
              <>
                <Button type="button" variant="secondary" size="sm" onClick={reset}>
                  Back
                </Button>
                <Button
                  type="button"
                  variant="primary"
                  size="sm"
                  disabled={!canApply}
                  onClick={apply}
                >
                  Add filter
                </Button>
              </>
            }
          >
            <FilterEditor
              field={picked}
              op={op}
              values={values}
              onOpChange={o => {
                setValues(v => carryValues(op, o, v))
                setOp(o)
              }}
              onValuesChange={setValues}
            />
          </FilterPanel>
        )}
      </PopoverContent>
    </Popover>
  )
}
