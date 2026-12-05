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
  /** Cards side by side, or one framed list, a row per choice with its line on the right. */
  layout?: 'cards' | 'list'
  disabled?: boolean
  className?: string
}

const COLUMNS = {
  1: 'grid-cols-1',
  2: 'sm:grid-cols-2',
  3: 'sm:grid-cols-3',
  4: 'sm:grid-cols-2 lg:grid-cols-4',
} as const

/** The list's rows: one frame around them all, a hairline between, the chosen one lit. */
const LIST = 'gap-0 overflow-hidden rounded-lg border-[0.5px] border-foreground/12'
const LIST_ROW =
  'items-center rounded-none border-x-0 border-b-0 border-t-[0.5px] border-foreground/12 first:border-t-0 hover:border-foreground/12 data-[state=checked]:border-foreground/12 bg-transparent px-3 py-2.5 shadow-none active:scale-100 hover:bg-foreground/[0.03] data-[state=checked]:bg-foreground/[0.04] data-[state=checked]:shadow-none'

/** One choice among a few, each a card with a line on what it means (see `RadioGroupCard`). */
export const ChoiceCards = <T extends string>({
  value,
  onChange,
  options,
  columns = 2,
  layout = 'cards',
  disabled,
  className,
}: ChoiceCardsProps<T>) => (
  <RadioGroup
    value={value}
    onValueChange={v => onChange(v as T)}
    disabled={disabled}
    className={cn('grid gap-2', layout === 'list' ? LIST : COLUMNS[columns], className)}
  >
    {layout === 'list'
      ? options.map(option => (
          <RadioGroupCard
            key={option.value}
            value={option.value}
            disabled={disabled || option.disabled}
            className={LIST_ROW}
          >
            <span className="flex min-w-0 flex-1 items-baseline justify-between gap-3">
              <span className="flex items-center gap-1.5 text-[13px] font-medium leading-[18px] text-foreground">
                {option.label}
                {option.badge}
              </span>
              {option.hint && (
                <span className="truncate text-xs leading-[16px] text-muted-foreground">
                  {option.hint}
                </span>
              )}
            </span>
          </RadioGroupCard>
        ))
      : null}
    {layout === 'cards' &&
      options.map(option => (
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
