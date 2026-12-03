import {
  Calendar,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
} from '@md/ui'
import { format } from 'date-fns'
import {
  CalendarIcon,
  Clock,
  CreditCard,
  InfinityIcon,
  Signature,
  Play,
  SquarePen,
} from 'lucide-react'
import { useFormContext, useWatch } from 'react-hook-form'

import { newTerm } from '@/features/quotes/editor/quoteSchedule'
import {
  DateFlyout,
  MENU_ITEM,
  SegmentTrigger,
  Ticked,
} from '@/pages/tenants/subscription/create/SpanControls'

import type { QuoteFormValues } from '@/features/quotes/editor/quoteFormSchema'
import type { QuoteScheduleState } from '@/features/quotes/editor/quoteSchedule'

/** The contract lengths offered, in months. */
const DURATIONS = [12, 24, 36, 6, 3, 1]

const months = (n: number) => (n === 1 ? '1 month' : `${n} months`)

const ACTIVATION_SHORT: Record<QuoteFormValues['activation_condition'], string | undefined> = {
  ON_START: undefined,
  ON_CHECKOUT: 'at checkout',
  MANUAL: 'manual',
}

/**
 * When the subscription starts: on the quote's signature or on a date, and when it becomes
 * active (on that start, once the customer completes checkout, or when you activate it). One
 * control for what "Starts" and "Becomes active" asked apart.
 */
export const QuoteStartSegment = ({
  checkoutAvailable,
  withDates = true,
}: {
  /** Checkout needs an online payment provider and online payment. */
  checkoutAvailable: boolean
  /** A template has no dates: only when it becomes active. */
  withDates?: boolean
}) => {
  const { control, setValue } = useFormContext<QuoteFormValues>()
  const [startDate, activation = 'ON_START'] = useWatch({
    control,
    name: ['start_date', 'activation_condition'],
  })
  const options = { shouldDirty: true, shouldValidate: true }
  const setStart = (date: Date | undefined) => setValue('start_date', date, options)
  const setActivation = (value: QuoteFormValues['activation_condition']) =>
    setValue('activation_condition', value, options)

  const start = !withDates ? 'Start' : startDate ? format(startDate, 'MMM d, yyyy') : 'On signature'
  const how = ACTIVATION_SHORT[activation]

  return (
    <DropdownMenu modal={false}>
      <SegmentTrigger icon={startDate ? <CalendarIcon /> : <Signature />}>
        {start}
        {how && <span className="text-muted-foreground">· {how}</span>}
      </SegmentTrigger>
      <DropdownMenuContent align="start" className="w-60">
        {withDates && (
          <>
            <DropdownMenuLabel className="text-xs font-normal text-muted-foreground">
              Starts
            </DropdownMenuLabel>
            <DropdownMenuItem className={MENU_ITEM} onSelect={() => setStart(undefined)}>
              <Signature />
              On signature
              <Ticked on={!startDate} />
            </DropdownMenuItem>
            <DropdownMenuSub>
              <DropdownMenuSubTrigger className={MENU_ITEM}>
                <CalendarIcon />
                Start date
              </DropdownMenuSubTrigger>
              <DropdownMenuSubContent className="p-0">
                <DateFlyout
                  selected={startDate}
                  defaultMonth={startDate ?? new Date()}
                  onSelect={setStart}
                />
              </DropdownMenuSubContent>
            </DropdownMenuSub>
            <DropdownMenuSeparator />
          </>
        )}
        <DropdownMenuLabel>Becomes active</DropdownMenuLabel>
        <DropdownMenuItem onSelect={() => setActivation('ON_START')}>
          <Play />
          On the start
          <Ticked on={activation === 'ON_START'} />
        </DropdownMenuItem>
        <DropdownMenuItem
          disabled={!checkoutAvailable}
          onSelect={() => setActivation('ON_CHECKOUT')}
        >
          <CreditCard />
          At checkout
          <Ticked on={activation === 'ON_CHECKOUT'} />
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={() => setActivation('MANUAL')}>
          <SquarePen />
          Manual start
          <Ticked on={activation === 'MANUAL'} />
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

/**
 * How long the subscription runs: forever, a contract of a number of months (its renewal and
 * cancellation set in the Contract block under the pricing), or until a date. One control for
 * what "Ends" and "Contract term" asked apart.
 */
export const QuoteEndSegment = ({
  schedule,
  onScheduleChange,
  contractAvailable,
}: {
  schedule: QuoteScheduleState
  onScheduleChange: (schedule: QuoteScheduleState) => void
  /** Contract terms are offered (the edition and the plan allow them). */
  contractAvailable: boolean
}) => {
  const { control, setValue } = useFormContext<QuoteFormValues>()
  const [startDate, endDate] = useWatch({ control, name: ['start_date', 'end_date'] })
  const term = schedule.term
  const setEnd = (date: Date | undefined) =>
    setValue('end_date', date, { shouldDirty: true, shouldValidate: true })

  const chooseForever = () => {
    setEnd(undefined)
    if (term) onScheduleChange({ ...schedule, term: undefined })
  }
  const chooseDuration = (n: number) => {
    setEnd(undefined)
    onScheduleChange({
      ...schedule,
      term: term ? { ...term, termMonths: n } : newTerm(n),
    })
  }
  const chooseDate = (date: Date) => {
    setEnd(date)
    if (term) onScheduleChange({ ...schedule, term: undefined })
  }

  const label = term
    ? `${months(term.termMonths)}${term.autoRenew ? ', renews' : ''}`
    : endDate
      ? format(endDate, 'MMM d, yyyy')
      : 'Forever'

  return (
    <DropdownMenu modal={false}>
      <SegmentTrigger icon={term ? <Clock /> : endDate ? <CalendarIcon /> : <InfinityIcon />}>
        {label}
      </SegmentTrigger>
      <DropdownMenuContent align="start" className="w-56">
        <DropdownMenuSub>
          <DropdownMenuSubTrigger disabled={!contractAvailable}>
            <Clock />
            Duration
            <Ticked on={Boolean(term)} />
          </DropdownMenuSubTrigger>
          <DropdownMenuSubContent className="w-44">
            {DURATIONS.map(n => (
              <DropdownMenuItem key={n} onSelect={() => chooseDuration(n)}>
                {months(n)}
                <Ticked on={term?.termMonths === n} />
              </DropdownMenuItem>
            ))}
          </DropdownMenuSubContent>
        </DropdownMenuSub>
        <DropdownMenuItem onSelect={chooseForever}>
          <InfinityIcon />
          Forever
          <Ticked on={!term && !endDate} />
        </DropdownMenuItem>
        <DropdownMenuSub>
          <DropdownMenuSubTrigger>
            <CalendarIcon />
            Select date
            <Ticked on={!term && Boolean(endDate)} />
          </DropdownMenuSubTrigger>
          <DropdownMenuSubContent className="p-0">
            <Calendar
              mode="single"
              captionLayout="dropdown"
              selected={endDate}
              defaultMonth={endDate ?? startDate}
              disabled={startDate ? { before: startDate } : undefined}
              onSelect={date => date && chooseDate(date)}
            />
          </DropdownMenuSubContent>
        </DropdownMenuSub>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
