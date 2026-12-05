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
import { addDays, addMonths, format } from 'date-fns'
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

import { CommitmentSub } from '@/features/quotes/editor/CommitmentMenu'
import { lengthWords, newTerm, withLength } from '@/features/quotes/editor/quoteSchedule'
import {
  DateFlyout,
  MENU_ITEM,
  SegmentTrigger,
  Ticked,
} from '@/pages/tenants/subscription/create/SpanControls'

import type { QuoteFormValues } from '@/features/quotes/editor/quoteFormSchema'
import type { QuoteScheduleState } from '@/features/quotes/editor/quoteSchedule'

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
 * How long the subscription runs: a commitment (its renewal and cancellation in Terms, under the
 * pricing), until cancelled, or until a date; the three exclude each other. With phases, the last
 * phase's end: the commitment then passes where that phase starts (`min`).
 */
export const QuoteEndSegment = ({
  schedule,
  onScheduleChange,
  contractAvailable,
  planMonths,
  step = 1,
  min,
  trialDays = 0,
}: {
  schedule: QuoteScheduleState
  onScheduleChange: (schedule: QuoteScheduleState) => void
  /** Contract terms are offered (the edition and the plan allow them). */
  contractAvailable: boolean
  /** The plan's default length, marked among the presets. */
  planMonths?: number
  /** Every fee's billing period ends with the commitment: its length moves in this step. */
  step?: number
  /** Months from the billing start the commitment must pass: where the last phase starts. */
  min?: number
  /** The trial before the billing start, where the commitment starts. */
  trialDays?: number
}) => {
  const { control, setValue } = useFormContext<QuoteFormValues>()
  const [startDate, endDate] = useWatch({ control, name: ['start_date', 'end_date'] })
  const term = schedule.term
  const setEnd = (date: Date | undefined) =>
    setValue('end_date', date, { shouldDirty: true, shouldValidate: true })

  const chooseUntilCancelled = () => {
    setEnd(undefined)
    if (term) onScheduleChange({ ...schedule, term: undefined })
  }
  const chooseCommitment = (n: number) => {
    setEnd(undefined)
    onScheduleChange({
      ...schedule,
      term: term ? withLength(term, n) : newTerm(n),
    })
  }
  const chooseDate = (date: Date) => {
    setEnd(date)
    if (term) onScheduleChange({ ...schedule, term: undefined })
  }

  // Signed on a date: the commitment's end reads as one, counted from the billing start.
  const label = term
    ? startDate
      ? `${lengthWords(term.termMonths)}, to ${format(addMonths(addDays(startDate, trialDays), term.termMonths), 'MMM d, yyyy')}`
      : `${lengthWords(term.termMonths)}, ${term.autoRenew ? 'renews' : 'then ends'}`
    : endDate
      ? `Until ${format(endDate, 'MMM d, yyyy')}`
      : 'Until cancelled'

  return (
    <DropdownMenu modal={false}>
      <SegmentTrigger icon={term ? <Clock /> : endDate ? <CalendarIcon /> : <InfinityIcon />}>
        {label}
      </SegmentTrigger>
      <DropdownMenuContent align="start" className="w-60">
        <CommitmentSub
          months={term?.termMonths}
          planMonths={planMonths}
          step={step}
          min={min}
          disabled={!contractAvailable}
          onChoose={chooseCommitment}
        />
        <DropdownMenuSeparator />
        <DropdownMenuItem className={MENU_ITEM} onSelect={chooseUntilCancelled}>
          <InfinityIcon />
          Until cancelled
          <Ticked on={!term && !endDate} />
        </DropdownMenuItem>
        <DropdownMenuSub>
          <DropdownMenuSubTrigger className={MENU_ITEM}>
            <CalendarIcon />
            Until a date
            <Ticked on={!term && Boolean(endDate)} />
          </DropdownMenuSubTrigger>
          <DropdownMenuSubContent className="p-0">
            <Calendar
              mode="single"
              captionLayout="dropdown"
              selected={term ? undefined : endDate}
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
