import { GenericFormField, RadioGroup, RadioGroupCard, cn } from '@md/ui'

import type { ReactNode } from 'react'
import type { Control, FieldPath, FieldValues } from 'react-hook-form'

export type ChoiceCardOption<T extends string = string> = {
  value: T
  label: string
  hint?: string
  icon?: ReactNode
  /** Beside the label, e.g. the upgrade chip of a locked option. */
  badge?: ReactNode
  disabled?: boolean
}

type ChoiceCardsProps<T extends string> = {
  value: T | undefined
  onChange: (value: T) => void
  options: readonly ChoiceCardOption<T>[]
  columns?: 1 | 2 | 3 | 4
  disabled?: boolean
  className?: string
}

const COLUMNS = {
  1: 'grid-cols-1',
  2: 'sm:grid-cols-2',
  3: 'sm:grid-cols-3',
  4: 'sm:grid-cols-2 lg:grid-cols-4',
} as const

/** One choice among a few, each a card with a line on what it means (see `RadioGroupCard`). */
export const ChoiceCards = <T extends string>({
  value,
  onChange,
  options,
  columns = 2,
  disabled,
  className,
}: ChoiceCardsProps<T>) => (
  <RadioGroup
    value={value}
    onValueChange={v => onChange(v as T)}
    disabled={disabled}
    className={cn('grid gap-2', COLUMNS[columns], className)}
  >
    {options.map(option => (
      <RadioGroupCard
        key={option.value}
        value={option.value}
        disabled={disabled || option.disabled}
        // Beside an icon tile the radio takes the top right; otherwise it leads the text.
        indicator={option.icon ? 'corner' : 'leading'}
      >
        {option.icon && <span className="mt-choice-icon [&_svg]:size-3.5">{option.icon}</span>}
        <span className={cn('flex min-w-0 flex-col gap-0.5', option.icon && 'pr-6')}>
          <span className="flex items-center gap-1.5 text-[13px] font-medium leading-[18px] text-foreground">
            {option.label}
            {option.badge}
          </span>
          {option.hint && (
            <span className="text-xs leading-[16px] text-muted-foreground">{option.hint}</span>
          )}
        </span>
      </RadioGroupCard>
    ))}
  </RadioGroup>
)

type ChoiceCardsFormFieldProps<TFieldValues extends FieldValues, T extends string> = Omit<
  ChoiceCardsProps<T>,
  'value' | 'onChange'
> & {
  control: Control<TFieldValues>
  name: FieldPath<TFieldValues>
  label?: string
  onValueChange?: (value: T) => void
}

/**
 * The cards as a form field, framed like every other field (GenericFormField): the inputs' label
 * style, 8px from the label to the cards, and the error under them.
 */
export const ChoiceCardsFormField = <TFieldValues extends FieldValues, T extends string>({
  control,
  name,
  label,
  onValueChange,
  ...props
}: ChoiceCardsFormFieldProps<TFieldValues, T>) => (
  <GenericFormField
    control={control}
    name={name}
    label={label}
    render={({ field }) => (
      <ChoiceCards
        {...props}
        value={field.value}
        onChange={v => {
          field.onChange(v)
          onValueChange?.(v)
        }}
      />
    )}
  />
)
