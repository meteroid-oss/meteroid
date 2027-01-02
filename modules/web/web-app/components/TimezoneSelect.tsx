import {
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
import { ComboboxFormField } from '@ui/components'
import { Check, ChevronsUpDown } from 'lucide-react'
import { useMemo, useState } from 'react'
import { Control, FieldPath, FieldValues, useWatch } from 'react-hook-form'

import { timezoneOptions } from '@/lib/utils/timezones'

const KNOWN_ZONES = Intl.supportedValuesOf('timeZone')

interface Props<TFieldValues extends FieldValues, TName extends FieldPath<TFieldValues>> {
  name: TName
  control: Control<TFieldValues>
  label?: string
  description?: string
  disabled?: boolean
  containerClassName?: string
  layout?: 'vertical' | 'horizontal' | null
  /** The label of an empty value, offered first; without it, a zone is required. */
  unsetLabel?: string
}

export function TimezoneSelect<
  TFieldValues extends FieldValues,
  TName extends FieldPath<TFieldValues>,
>({
  name,
  control,
  label = 'Timezone',
  description,
  disabled,
  containerClassName,
  layout = 'vertical',
  unsetLabel,
}: Props<TFieldValues, TName>) {
  const value = useWatch({ control, name }) as string | undefined
  const options = useMemo(() => {
    const zones = timezoneOptions(KNOWN_ZONES, value || undefined)
    return unsetLabel ? [{ label: unsetLabel, value: '', keywords: [unsetLabel] }, ...zones] : zones
  }, [value, unsetLabel])
  return (
    <ComboboxFormField
      name={name}
      label={label}
      control={control}
      description={description}
      disabled={disabled}
      containerClassName={containerClassName}
      layout={layout}
      placeholder={unsetLabel ?? 'UTC'}
      options={options}
      hasSearch
    />
  )
}

export interface TimezonePickerOption {
  label: string
  value: string
  group: string
}

/**
 * A timezone picked outside a form: an empty value reads as `unsetLabel`, and `extra` options
 * (fields holding a zone, say) come before the zones.
 */
export const TimezonePicker = ({
  value,
  onChange,
  unsetLabel,
  extra = [],
  disabled,
  className,
}: {
  value: string
  onChange: (value: string) => void
  unsetLabel: string
  extra?: TimezonePickerOption[]
  disabled?: boolean
  className?: string
}) => {
  const [open, setOpen] = useState(false)
  const zone = value && !extra.some(option => option.value === value) ? value : undefined
  const zones = useMemo(() => timezoneOptions(KNOWN_ZONES, zone), [zone])
  const chosen =
    extra.find(option => option.value === value) ?? zones.find(option => option.value === value)
  const pick = (next: string) => {
    onChange(next)
    setOpen(false)
  }
  const tick = (option: string) => (
    <Check
      size={14}
      className={cn('ml-auto', option === value ? 'opacity-100' : 'opacity-0')}
      aria-hidden
    />
  )
  const groups = [...new Set(extra.map(option => option.group))]
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          role="combobox"
          aria-expanded={open}
          disabled={disabled}
          className={cn(
            'flex h-8 w-full items-center justify-between gap-2 whitespace-nowrap rounded-md border border-field-border bg-field px-3 py-1 text-left text-[13px] text-field-foreground transition-[border-color,box-shadow] focus:outline-none focus-visible:border-foreground/25 focus-visible:ring-[3px] focus-visible:ring-foreground/8 disabled:cursor-not-allowed disabled:opacity-50',
            className
          )}
        >
          <span className={cn('truncate', !value && 'text-field-placeholder')}>
            {value ? (chosen?.label ?? value) : unsetLabel}
          </span>
          <ChevronsUpDown size={14} className="shrink-0 text-field-placeholder" aria-hidden />
        </button>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-[var(--radix-popover-trigger-width)] min-w-80 p-0">
        <Command>
          <CommandInput placeholder="Search timezones" />
          <CommandList className="max-h-80">
            <CommandEmpty>No timezone matches.</CommandEmpty>
            <CommandGroup>
              <CommandItem value={`unset ${unsetLabel}`} onSelect={() => pick('')}>
                {unsetLabel}
                {tick('')}
              </CommandItem>
            </CommandGroup>
            {groups.map(group => (
              <CommandGroup key={group} heading={group}>
                {extra
                  .filter(option => option.group === group)
                  .map(option => (
                    <CommandItem
                      key={option.value}
                      value={`${option.label} ${option.value}`}
                      onSelect={() => pick(option.value)}
                    >
                      <span className="truncate">{option.label}</span>
                      {tick(option.value)}
                    </CommandItem>
                  ))}
              </CommandGroup>
            ))}
            <CommandGroup heading="Timezones">
              {zones.map(option => (
                <CommandItem
                  key={option.value}
                  value={option.value}
                  keywords={option.keywords}
                  onSelect={() => pick(option.value)}
                >
                  <span className="truncate">{option.label}</span>
                  {tick(option.value)}
                </CommandItem>
              ))}
            </CommandGroup>
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  )
}
