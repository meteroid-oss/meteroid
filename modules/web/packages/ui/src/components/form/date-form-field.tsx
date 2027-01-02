import { ComponentProps } from 'react'
import { Matcher } from 'react-day-picker'
import { Control, FieldPath, FieldValues, UseControllerProps } from 'react-hook-form'

import { cn } from '@ui/lib'

import { DatePicker } from '..'

import { GenericFormField, GenericFormFieldVariantProps } from './generic-form-field'
import { destructuredFormProps } from './utils'

interface DateFormFieldProps<
  TFieldValues extends FieldValues,
  TName extends FieldPath<TFieldValues>,
>
  extends
    Omit<
      ComponentProps<typeof DatePicker>,
      'defaultValue' | 'name' | 'disabled' | 'hidden' | 'mode' | 'onSelect'
    >,
    UseControllerProps<TFieldValues, TName> {
  label: string
  key?: string
  containerClassName?: string
  labelClassName?: string
  control: Control<TFieldValues>
  description?: string
  /** The days that can't be picked, greyed out in the calendar. */
  disabledDays?: Matcher | Matcher[]
}

export const DateFormField = <
  TFieldValues extends FieldValues = FieldValues,
  TName extends FieldPath<TFieldValues> = FieldPath<TFieldValues>,
>({
  disabledDays,
  ...props
}: DateFormFieldProps<TFieldValues, TName> & GenericFormFieldVariantProps) => {
  const { inputProps, ...formFieldProps } = destructuredFormProps(props)

  return (
    <GenericFormField
      {...formFieldProps}
      // The picker is a button: kept a row in the horizontal layout's column cell, as the select.
      className={cn('flex-row', formFieldProps.className)}
      render={({ field, className }) => {
        return (
          <DatePicker
            captionLayout="dropdown"
            {...field}
            {...inputProps}
            mode="single"
            selected={field.value}
            date={field.value}
            onSelect={field.onChange}
            disabled={disabledDays}
            className={className}
          />
        )
      }}
    />
  )
}
