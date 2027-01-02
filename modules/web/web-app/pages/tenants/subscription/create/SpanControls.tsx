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
  DropdownMenuTrigger,
  cn,
} from '@md/ui'
import { addMonths, differenceInCalendarDays, format, isSameDay } from 'date-fns'
import {
  ArrowRight,
  CalendarIcon,
  Check,
  ChevronDown,
  Clock,
  CreditCard,
  InfinityIcon,
  PenLine,
  Signature,
} from 'lucide-react'

import { Labelled } from '@/features/pricing/lines/Island'
import { CommitmentSub } from '@/features/quotes/editor/CommitmentMenu'
import { lengthWords } from '@/features/quotes/editor/quoteSchedule'
import { dayToPickerDate } from '@/lib/utils/date'
import { ActivationCondition } from '@/rpc/api/subscriptions/v1/models_pb'

import type { ReactNode } from 'react'

/** The lengths offered for a subscription's duration, in months. */
export const DURATIONS = [1, 3, 6, 12, 24, 36]

const months = (n: number) => (n === 1 ? '1 month' : `${n} months`)

/** `today` is the customer's yyyy-MM-dd; without a customer, the viewer's. */
const isToday = (date: Date, today?: string) =>
  today ? format(date, 'yyyy-MM-dd') === today : differenceInCalendarDays(date, new Date()) === 0

const dayLabel = (date: Date, today?: string) =>
  isToday(date, today) ? 'Today' : format(date, 'MMM d, yyyy')

/**
 * The span control's frame: when it starts → (a trial) → how long it lasts, segments side by side
 * split by hairlines, on a field's fill with a 1px drop.
 */
export const Span = ({ children }: { children: ReactNode }) => (
  <div className="inline-flex h-[30px] max-w-full items-stretch self-start overflow-hidden rounded-md border-[0.5px] border-foreground/13 bg-white text-xs shadow-[0_1px_1px_rgb(0_0_0/0.04)] dark:bg-white/[0.02] dark:shadow-[0_1px_1px_rgb(0_0_0/0.18)] [&>*+*]:border-l-[0.5px] [&>*+*]:border-foreground/13">
    {children}
  </div>
)

/** The arrow between two segments. */
export const SpanArrow = () => (
  <span
    aria-hidden
    className="flex items-center bg-black/[0.02] px-2 text-muted-foreground dark:bg-white/[0.02]"
  >
    <ArrowRight size={13} />
  </span>
)

/** A segment that only says (where a phase follows on, the trial): quieter, not a button. */
export const FixedSegment = ({ children }: { children: ReactNode }) => (
  <span className="flex items-center whitespace-nowrap px-2.5 text-muted-foreground">
    {children}
  </span>
)

/**
 * When it starts → how long it lasts, under its label: a span without phases. A trial is its own
 * line; the end's date already counts it.
 */
export const SpanHeading = ({ start, end }: { start: ReactNode; end: ReactNode }) => (
  <Labelled label="Duration">
    <Span>
      {start}
      <SpanArrow />
      {end}
    </Span>
  </Labelled>
)

/** A segment of the span control: icon, what it says and its chevron, opening its menu. */
export const SegmentTrigger = ({
  icon,
  disabled,
  label,
  children,
}: {
  icon: ReactNode
  disabled?: boolean
  label?: string
  children: ReactNode
}) => (
  <DropdownMenuTrigger asChild disabled={disabled}>
    <button
      type="button"
      aria-label={label}
      className="flex items-center gap-1.5 whitespace-nowrap px-2.5 text-xs font-medium text-foreground transition-colors hover:bg-foreground/[0.04] focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-foreground/25 disabled:opacity-50 data-[state=open]:bg-foreground/[0.05] [&_svg]:size-[13px] [&_svg]:shrink-0"
    >
      <span className="text-muted-foreground">{icon}</span>
      {children}
      <ChevronDown className="text-muted-foreground" aria-hidden />
    </button>
  </DropdownMenuTrigger>
)

export const Ticked = ({ on }: { on: boolean }) =>
  on ? <Check className="ml-auto size-3.5 text-foreground" aria-hidden /> : null

/** A menu item's leading icon, muted. */
export const MENU_ITEM = 'gap-2 [&>svg:first-child]:text-muted-foreground'

/**
 * A date in a flyout: the month and year to pick, the days from Monday, today underlined (the
 * customer's when given, else the viewer's); under them the date picked, in words.
 */
export const DateFlyout = ({
  selected,
  defaultMonth,
  disabledBefore,
  today,
  onSelect,
}: {
  selected?: Date
  defaultMonth?: Date
  disabledBefore?: Date
  /** The customer's today (yyyy-MM-dd). */
  today?: string
  onSelect: (date: Date) => void
}) => (
  <div className="flex w-[300px] flex-col">
    <Calendar
      mode="single"
      captionLayout="dropdown"
      weekStartsOn={1}
      selected={selected}
      defaultMonth={selected ?? defaultMonth}
      disabled={disabledBefore ? { before: disabledBefore } : undefined}
      today={today ? dayToPickerDate(today) : undefined}
      onSelect={date => date && onSelect(date)}
      modifiersClassNames={{
        today:
          '[&>button]:relative [&>button]:after:absolute [&>button]:after:bottom-[5px] [&>button]:after:left-1/2 [&>button]:after:h-[1.5px] [&>button]:after:w-2 [&>button]:after:-translate-x-1/2 [&>button]:after:rounded-[1px] [&>button]:after:bg-current',
      }}
      className="pb-2"
    />
    <div className="mx-3 flex items-center justify-between border-t-[0.5px] border-foreground/[0.08] py-2.5 text-xs">
      <span className="text-muted-foreground">Date</span>
      <span>{selected ? format(selected, 'EEE, MMM d, yyyy') : 'None'}</span>
    </div>
  </div>
)

/**
 * When the subscription starts: once activated by hand, once the customer completes checkout (or,
 * for a quote, on signature), or on a date picked in its flyout.
 */
export const StartSegment = ({
  startDate,
  today,
  activation,
  checkoutAvailable,
  onChange,
  signature,
}: {
  startDate: Date
  /** The customer's today (yyyy-MM-dd), once loaded. */
  today?: string
  activation: ActivationCondition
  /** Checkout needs an online payment provider. */
  checkoutAvailable: boolean
  onChange: (patch: { startDate?: Date; activationCondition: ActivationCondition }) => void
  /** A quote's: on signature in place of at checkout. */
  signature?: { on: boolean; onSelect: () => void }
}) => {
  const manual = activation === ActivationCondition.MANUAL
  const checkout = activation === ActivationCondition.ON_CHECKOUT
  const signed = signature?.on ?? false
  return (
    <DropdownMenu modal={false}>
      <SegmentTrigger
        label="When it starts"
        icon={
          signed ? (
            <Signature />
          ) : manual ? (
            <PenLine />
          ) : checkout ? (
            <CreditCard />
          ) : (
            <CalendarIcon />
          )
        }
      >
        {signed
          ? 'On signature'
          : manual
            ? 'Manual start'
            : checkout
              ? 'At checkout'
              : dayLabel(startDate, today)}
      </SegmentTrigger>
      <DropdownMenuContent align="start" className="w-60">
        <DropdownMenuLabel className="text-xs font-normal text-muted-foreground">
          Starts
        </DropdownMenuLabel>
        {signature ? (
          <DropdownMenuItem className={MENU_ITEM} onSelect={signature.onSelect}>
            <Signature />
            On signature
            <Ticked on={signed} />
          </DropdownMenuItem>
        ) : (
          <>
            <DropdownMenuItem
              className={MENU_ITEM}
              onSelect={() => onChange({ activationCondition: ActivationCondition.MANUAL })}
            >
              <PenLine />
              Manual start
              <Ticked on={manual} />
            </DropdownMenuItem>
            {checkoutAvailable && (
              <DropdownMenuItem
                className={MENU_ITEM}
                onSelect={() => onChange({ activationCondition: ActivationCondition.ON_CHECKOUT })}
              >
                <CreditCard />
                At checkout
                <Ticked on={checkout} />
              </DropdownMenuItem>
            )}
          </>
        )}
        <DropdownMenuSub>
          <DropdownMenuSubTrigger className={MENU_ITEM}>
            <CalendarIcon />
            Start date
          </DropdownMenuSubTrigger>
          <DropdownMenuSubContent className="p-0">
            <DateFlyout
              selected={!manual && !checkout && !signed ? startDate : undefined}
              defaultMonth={startDate}
              today={today}
              onSelect={date =>
                onChange({ startDate: date, activationCondition: ActivationCondition.ON_START })
              }
            />
          </DropdownMenuSubContent>
        </DropdownMenuSub>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

/**
 * How long it lasts. With a `commitment`: the length the customer commits to (its renewal and
 * cancellation in Terms, under the pricing), until cancelled, or until a date; the three exclude
 * each other. Without one: a number of months or a date, both an end date.
 */
export const EndSegment = ({
  startDate,
  endDate,
  onChange,
  ending = false,
  disabled = false,
  commitment,
}: {
  /** Where the duration counts from: the billing start. */
  startDate: Date
  endDate?: Date
  onChange: (endDate: Date | undefined) => void
  /** The last of several phases: "Until cancelled", "Ends after 12 months". */
  ending?: boolean
  disabled?: boolean
  commitment?: {
    /** The commitment held, in months; none: no commitment. */
    months?: number
    renews: boolean
    /** The plan's default length, marked among the presets. */
    planMonths?: number
    step: number
    /** Months from `startDate` the commitment must pass: where the last phase starts. */
    min?: number
    /** A length, or none: until cancelled or until a date (with `onChange`). */
    onChoose: (months: number | undefined) => void
  }
}) => {
  if (commitment)
    return (
      <CommitmentEnd
        startDate={startDate}
        endDate={endDate}
        onChange={onChange}
        disabled={disabled}
        commitment={commitment}
      />
    )
  const duration = endDate
    ? DURATIONS.find(n => isSameDay(addMonths(startDate, n), endDate))
    : undefined
  const label = !endDate
    ? ending
      ? 'Until cancelled'
      : 'Forever'
    : duration
      ? ending
        ? `Ends after ${months(duration)}`
        : months(duration)
      : ending
        ? `Ends ${format(endDate, 'MMM d, yyyy')}`
        : format(endDate, 'MMM d, yyyy')
  const forever = (
    <DropdownMenuItem className={MENU_ITEM} onSelect={() => onChange(undefined)}>
      <InfinityIcon />
      {ending ? 'Until cancelled' : 'Forever'}
      <Ticked on={!endDate} />
    </DropdownMenuItem>
  )
  return (
    <DropdownMenu modal={false}>
      <SegmentTrigger
        label="How long it lasts"
        disabled={disabled}
        icon={!endDate ? <InfinityIcon /> : duration ? <Clock /> : <CalendarIcon />}
      >
        {label}
      </SegmentTrigger>
      <DropdownMenuContent align="start" className="w-60">
        <DropdownMenuLabel className="text-xs font-normal text-muted-foreground">
          {ending ? 'The subscription ends' : 'Duration'}
        </DropdownMenuLabel>
        {ending && (
          <>
            {forever}
            <DropdownMenuSeparator />
          </>
        )}
        {DURATIONS.map(n => (
          <DropdownMenuItem
            key={n}
            className={MENU_ITEM}
            onSelect={() => onChange(addMonths(startDate, n))}
          >
            <Clock />
            {ending ? `After ${months(n)}` : months(n)}
            <Ticked on={duration === n} />
          </DropdownMenuItem>
        ))}
        <DropdownMenuSeparator />
        {!ending && forever}
        <UntilDate
          startDate={startDate}
          endDate={endDate}
          selected={endDate && !duration ? endDate : undefined}
          onChange={onChange}
        />
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

const UntilDate = ({
  startDate,
  endDate,
  selected,
  onChange,
  ticked = false,
}: {
  startDate: Date
  endDate?: Date
  selected?: Date
  onChange: (endDate: Date) => void
  ticked?: boolean
}) => (
  <DropdownMenuSub>
    <DropdownMenuSubTrigger className={cn(MENU_ITEM)}>
      <CalendarIcon />
      Until a date
      <Ticked on={ticked} />
    </DropdownMenuSubTrigger>
    <DropdownMenuSubContent className="p-0">
      <DateFlyout
        selected={selected}
        defaultMonth={endDate ?? addMonths(startDate, 12)}
        disabledBefore={startDate}
        onSelect={onChange}
      />
    </DropdownMenuSubContent>
  </DropdownMenuSub>
)

/** The end as a commitment: "1 year, to Dec 18, 2027", until cancelled, or until a date. */
const CommitmentEnd = ({
  startDate,
  endDate,
  onChange,
  disabled,
  commitment,
}: {
  startDate: Date
  endDate?: Date
  onChange: (endDate: Date | undefined) => void
  disabled: boolean
  commitment: NonNullable<Parameters<typeof EndSegment>[0]['commitment']>
}) => {
  const n = commitment.months
  // Shorter than where the last phase starts: the server refuses it, the step says why.
  const short = Boolean(n && commitment.min !== undefined && n <= commitment.min)
  const label = n
    ? `${lengthWords(n)}, to ${format(addMonths(startDate, n), 'MMM d, yyyy')}`
    : endDate
      ? `Until ${format(endDate, 'MMM d, yyyy')}`
      : 'Until cancelled'
  return (
    <DropdownMenu modal={false}>
      <SegmentTrigger
        label="How long it lasts"
        disabled={disabled}
        icon={n ? <Clock /> : endDate ? <CalendarIcon /> : <InfinityIcon />}
      >
        <span className={cn(short && 'text-destructive')}>{label}</span>
      </SegmentTrigger>
      <DropdownMenuContent align="start" className="w-60">
        <CommitmentSub
          months={n}
          planMonths={commitment.planMonths}
          step={commitment.step}
          min={commitment.min}
          onChoose={commitment.onChoose}
        />
        <DropdownMenuSeparator />
        <DropdownMenuItem
          className={MENU_ITEM}
          onSelect={() => {
            commitment.onChoose(undefined)
            onChange(undefined)
          }}
        >
          <InfinityIcon />
          Until cancelled
          <Ticked on={!n && !endDate} />
        </DropdownMenuItem>
        <UntilDate
          startDate={startDate}
          endDate={endDate}
          selected={n ? undefined : endDate}
          ticked={!n && Boolean(endDate)}
          onChange={date => {
            commitment.onChoose(undefined)
            onChange(date)
          }}
        />
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
