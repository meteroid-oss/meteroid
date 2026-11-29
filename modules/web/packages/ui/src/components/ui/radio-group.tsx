import * as RadioGroupPrimitive from '@radix-ui/react-radio-group'
import { Circle } from 'lucide-react'
import * as React from 'react'

import { cn } from '@ui/lib/utils'

const RadioGroup = React.forwardRef<
  React.ElementRef<typeof RadioGroupPrimitive.Root>,
  React.ComponentPropsWithoutRef<typeof RadioGroupPrimitive.Root>
>(({ className, ...props }, ref) => {
  return <RadioGroupPrimitive.Root className={cn('grid gap-2', className)} {...props} ref={ref} />
})
RadioGroup.displayName = RadioGroupPrimitive.Root.displayName

const RadioGroupItem = React.forwardRef<
  React.ElementRef<typeof RadioGroupPrimitive.Item>,
  React.ComponentPropsWithoutRef<typeof RadioGroupPrimitive.Item>
>(({ className, ...props }, ref) => {
  return (
    <RadioGroupPrimitive.Item
      ref={ref}
      className={cn(
        'aspect-square h-4 w-4 rounded-full border border-foreground text-foreground ring-offset-background focus:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:cursor-not-allowed disabled:opacity-50',
        className
      )}
      {...props}
    >
      <RadioGroupPrimitive.Indicator className="flex items-center justify-center">
        <Circle className="h-2.5 w-2.5 fill-current text-current" />
      </RadioGroupPrimitive.Indicator>
    </RadioGroupPrimitive.Item>
  )
})
RadioGroupItem.displayName = RadioGroupPrimitive.Item.displayName

/**
 * A choice as a whole card: the item is the card, its content the label. Its radio leads the text
 * (`indicator="leading"`, the default) or takes the top-right corner beside an icon tile
 * (`"corner"`). The dot stays in the DOM (no Indicator, which Radix unmounts) so it can animate
 * both ways; look and motion come from `mt-choice` in main.css.
 */
const RadioGroupCard = React.forwardRef<
  React.ElementRef<typeof RadioGroupPrimitive.Item>,
  React.ComponentPropsWithoutRef<typeof RadioGroupPrimitive.Item> & {
    indicator?: 'leading' | 'corner'
  }
>(({ className, children, indicator = 'leading', ...props }, ref) => (
  <RadioGroupPrimitive.Item
    ref={ref}
    data-indicator={indicator}
    className={cn('mt-choice', className)}
    {...props}
  >
    <span aria-hidden className="mt-choice-radio" />
    {children}
  </RadioGroupPrimitive.Item>
))
RadioGroupCard.displayName = 'RadioGroupCard'

export { RadioGroup, RadioGroupCard, RadioGroupItem }
