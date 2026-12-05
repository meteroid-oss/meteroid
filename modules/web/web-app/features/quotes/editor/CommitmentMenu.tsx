import {
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  Input,
  cn,
} from '@md/ui'
import { Check, Clock } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'


import { Segmented } from '@/features/plans/charges/ChargeComposer'
import { hasTerm } from '@/features/plans/currencies/priceCells'
import { lengthWords } from '@/features/quotes/editor/quoteSchedule'
import { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'

import type { PriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'
import type { RefObject } from 'react'

/** The lengths offered at once; any other is typed. */
const PRESETS = [6, 12, 24, 36]
/** The longest commitment the server takes. */
const MAX_MONTHS = 120

const PERIOD_MONTHS: Record<BillingPeriod, number> = {
  [BillingPeriod.MONTHLY]: 1,
  [BillingPeriod.QUARTERLY]: 3,
  [BillingPeriod.SEMIANNUAL]: 6,
  [BillingPeriod.ANNUAL]: 12,
}

const gcd = (a: number, b: number): number => (b ? gcd(b, a % b) : a)

/**
 * The step a commitment's length moves in: every fee's billing period ends with it, as the server
 * asks. Monthly fees only: any whole month.
 */
export const commitmentStep = (components?: PriceComponent[]) =>
  (components ?? [])
    .flatMap(c => c.prices)
    .filter(hasTerm)
    .map(price => PERIOD_MONTHS[price.cadence] ?? 1)
    .reduce((step, months) => (step * months) / gcd(step, months), 1)

/** Why `months` can't be the commitment; undefined when it can. */
const lengthIssue = (months: number, step: number, min: number) => {
  if (!Number.isInteger(months) || months < 1) return 'A whole number, 1 or more.'
  if (months <= min) return `More than ${lengthWords(min)}: the last phase starts then.`
  if (months > MAX_MONTHS) return 'At most 10 years.'
  if (months % step !== 0)
    return step === 12
      ? 'A fee is billed yearly: a whole number of years.'
      : `A fee is billed every ${step} months: a multiple of ${step}.`
  return undefined
}

type Unit = 'months' | 'years'

/**
 * "Commitment ›" in a timeline's end menu: a number and a unit, or a preset. The plan's length is
 * marked; only lengths that end every fee's billing period, after `min` months, are offered.
 */
export const CommitmentSub = ({
  months,
  planMonths,
  step = 1,
  min = 0,
  disabled,
  onChoose,
}: {
  /** The commitment held; none: no commitment. */
  months?: number
  /** The plan's default length, marked among the presets. */
  planMonths?: number
  step?: number
  /** A length must be longer: the last phase starts after `min` months. */
  min?: number
  disabled?: boolean
  onChoose: (months: number) => void
}) => {
  // A preset picked wins over a length typed and not yet taken.
  const typed = useRef(false)
  const presets = [...new Set([...PRESETS, ...(planMonths ? [planMonths] : [])])]
    .filter(n => !lengthIssue(n, step, min))
    .sort((a, b) => a - b)
  return (
    <DropdownMenuSub>
      <DropdownMenuSubTrigger
        className="gap-2 [&>svg:first-child]:text-muted-foreground"
        disabled={disabled}
      >
        <Clock />
        <span className="flex-1">Commitment</span>
        {months ? <span className="text-muted-foreground">{lengthWords(months)}</span> : null}
      </DropdownMenuSubTrigger>
      <DropdownMenuSubContent className="w-64">
        <LengthField months={months} step={step} min={min} typed={typed} onChoose={onChoose} />
        {presets.length > 0 && (
          <>
            <DropdownMenuLabel className="text-xs font-normal text-muted-foreground">
              Presets
            </DropdownMenuLabel>
            {presets.map(n => (
              <DropdownMenuItem
                key={n}
                className="gap-2 [&>svg:first-child]:text-muted-foreground"
                onSelect={() => {
                  typed.current = false
                  onChoose(n)
                }}
              >
                <Clock />
                <span className="flex flex-1 flex-col">
                  {lengthWords(n)}
                  {n === planMonths && (
                    <span className="text-xs text-muted-foreground">The plan’s</span>
                  )}
                </span>
                {n === months && <Check className="ml-auto size-3.5 text-foreground" aria-hidden />}
              </DropdownMenuItem>
            ))}
          </>
        )}
      </DropdownMenuSubContent>
    </DropdownMenuSub>
  )
}

/**
 * A length typed: its number and unit. Taken on Enter, which closes the menu, or as the menu
 * closes; not on each key, so "18" never passes through 1 month (and its shorter notice).
 */
const LengthField = ({
  months,
  step,
  min,
  typed: edited,
  onChoose,
}: {
  months?: number
  step: number
  min: number
  /** Set once something is typed; a preset picked clears it. */
  typed: RefObject<boolean>
  onChoose: (months: number) => void
}) => {
  const [unit, setUnit] = useState<Unit>(!months || months % 12 === 0 ? 'years' : 'months')
  const [text, setText] = useState(months ? String(unit === 'years' ? months / 12 : months) : '')
  const toMonths = (t: string, u: Unit) =>
    t.trim() === '' ? undefined : Number(t) * (u === 'years' ? 12 : 1)
  const typed = toMonths(text, unit)
  const issue = typed === undefined ? undefined : lengthIssue(typed, step, min)
  const hint =
    issue ??
    (min
      ? `More than ${lengthWords(min)}: the last phase starts then.`
      : step === 1
        ? 'Any whole month: every fee is billed monthly.'
        : `In steps of ${lengthWords(step)}: every fee’s period ends with it.`)

  const change = (t: string, u: Unit) => {
    setText(t)
    setUnit(u)
    edited.current = true
  }
  // The length typed, taken once: on Enter, or as the field goes with the menu.
  const latest = useRef<() => void>(() => {})
  latest.current = () => {
    if (edited.current && typed !== undefined && typed !== months && !issue) onChoose(typed)
    edited.current = false
  }
  useEffect(() => {
    return () => latest.current()
  }, [])

  return (
    // Keys typed here are the field's, not the menu's type-ahead; Escape still closes the menu.
    <div
      className="flex flex-col gap-2 p-1.5"
      onKeyDown={e => e.key !== 'Escape' && e.stopPropagation()}
    >
      <div className="flex items-center gap-1.5">
        <Input
          aria-label="Commitment length"
          inputMode="numeric"
          value={text}
          placeholder="0"
          onChange={e => change(e.target.value.replace(/[^\d]/g, ''), unit)}
          onKeyDown={e => {
            if (e.key === 'Enter' && !issue) {
              latest.current()
              e.currentTarget.dispatchEvent(
                new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })
              )
            }
          }}
          aria-invalid={Boolean(issue)}
          className={cn('h-8 w-16 tabular-nums', issue && 'border-destructive')}
        />
        {/* The unit's tabs fill the rest of the row, each half of it. */}
        <div className="min-w-0 flex-1 [&_[role=tab]]:flex-1 [&_[role=tablist]]:flex [&_[role=tablist]]:w-full">
          <Segmented<Unit>
            label="Unit"
            value={unit}
            onChange={u => change(text, u)}
            options={[
              { value: 'months', label: 'Months' },
              { value: 'years', label: 'Years' },
            ]}
          />
        </div>
      </div>
      <p className={cn('px-0.5 text-xs', issue ? 'text-destructive' : 'text-muted-foreground')}>
        {hint}
      </p>
    </div>
  )
}
