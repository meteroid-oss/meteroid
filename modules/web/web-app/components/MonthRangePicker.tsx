import { Button, Popover, PopoverContent, PopoverTrigger, cn } from '@md/ui'
import { Calendar as CalendarIcon, ChevronDown, ChevronLeft, ChevronRight } from 'lucide-react'
import { KeyboardEvent, ReactNode, useEffect, useRef, useState } from 'react'

import {
  GRID_COLUMNS,
  MONTH_RANGE_PRESETS,
  clampMonth,
  clampRange,
  formatMonthRange,
  isMonthWithin,
  monthAt,
  monthFullLabel,
  monthLabel,
  monthNumberOf,
  monthOf,
  moveMonth,
  orderRange,
  pickMonth,
  sameRange,
  yearOf,
  type Month,
  type MonthBounds,
  type MonthRange,
  type MonthRangePreset,
} from './monthRange'

export interface MonthRangePickerProps extends MonthBounds {
  value: MonthRange
  onChange: (range: MonthRange) => void
  presets?: MonthRangePreset[]
  disabled?: boolean
  /** The accessible name of the trigger. */
  label?: string
  className?: string
  /** A chevron after the range, as a select's. */
  chevron?: boolean
}

/** A range of whole months: presets, or a start and an end month picked in a year's grid. */
export const MonthRangePicker = ({
  value,
  onChange,
  min,
  max,
  presets = MONTH_RANGE_PRESETS,
  disabled,
  label = 'Period',
  className,
  chevron = false,
}: MonthRangePickerProps) => {
  const [open, setOpen] = useState(false)
  const bounds = { min, max }
  const current = monthOf(new Date())
  const text = formatMonthRange(value)

  const choose = (range: MonthRange) => {
    onChange(range)
    setOpen(false)
  }

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          variant="outline"
          disabled={disabled}
          aria-label={`${label}: ${text}`}
          className={cn(
            'h-8 justify-start gap-2 rounded-md text-[13px] font-normal tabular-nums',
            className
          )}
        >
          <CalendarIcon className="h-3.5 w-3.5 text-muted-foreground" />
          {text}
          {chevron && <ChevronDown className="h-3.5 w-3.5 text-muted-foreground" />}
        </Button>
      </PopoverTrigger>
      <PopoverContent className="w-auto rounded-md p-0" align="end">
        <div className="flex flex-col sm:flex-row">
          {presets.length > 0 && (
            <div
              role="group"
              aria-label="Presets"
              className="flex flex-col gap-0.5 border-b-[0.5px] border-foreground/[0.102] p-2 sm:w-[150px] sm:border-b-0 sm:border-r-[0.5px]"
            >
              {presets.map(preset => {
                const range = clampRange(preset.range(current), bounds)
                const active = !!range && sameRange(range, value)
                return (
                  <Button
                    key={preset.label}
                    variant="ghost"
                    disabled={!range}
                    aria-pressed={active}
                    className={cn(
                      'h-8 justify-start px-2 text-[13px] font-normal',
                      active && 'bg-accent text-accent-foreground'
                    )}
                    onClick={() => range && choose(range)}
                  >
                    {preset.label}
                  </Button>
                )
              })}
            </div>
          )}
          <MonthGrid value={value} bounds={bounds} current={current} onPick={choose} />
        </div>
      </PopoverContent>
    </Popover>
  )
}

const MONTH_NUMBERS = Array.from({ length: 12 }, (_, i) => i)
const ROWS = Array.from({ length: 12 / GRID_COLUMNS }, (_, row) =>
  MONTH_NUMBERS.slice(row * GRID_COLUMNS, (row + 1) * GRID_COLUMNS)
)

// Mounted with the popover's content, so a half-picked range is dropped when it closes.
const MonthGrid = ({
  value,
  bounds,
  current,
  onPick,
}: {
  value: MonthRange
  bounds: MonthBounds
  current: Month
  onPick: (range: MonthRange) => void
}) => {
  const [focused, setFocused] = useState(() => clampMonth(value.to, bounds))
  const [anchor, setAnchor] = useState<Month | null>(null)
  const [hovered, setHovered] = useState<Month | null>(null)
  const buttons = useRef(new Map<Month, HTMLButtonElement>())
  const moveFocus = useRef(false)
  const year = yearOf(focused)
  const shown = anchor ? orderRange(anchor, hovered ?? anchor) : value

  useEffect(() => {
    if (!moveFocus.current) return
    moveFocus.current = false
    buttons.current.get(focused)?.focus()
  }, [focused])

  const pick = (month: Month) => {
    const next = pickMonth(anchor, month)
    setAnchor(next.anchor)
    setHovered(null)
    if (next.range) onPick(next.range)
  }

  const changeYear = (delta: number) =>
    setFocused(clampMonth(monthAt(year + delta, monthNumberOf(focused)), bounds))

  const onKeyDown = (event: KeyboardEvent) => {
    const target = moveMonth(focused, event.key, bounds)
    if (target === null) return
    event.preventDefault()
    if (target === focused) return
    moveFocus.current = true
    setFocused(target)
    if (anchor) setHovered(target)
  }

  return (
    <div className="p-3">
      <div className="flex h-7 items-center justify-between">
        <YearArrow
          label="Previous year"
          disabled={!!bounds.min && year <= yearOf(bounds.min)}
          onClick={() => changeYear(-1)}
        >
          <ChevronLeft className="h-4 w-4" />
        </YearArrow>
        <span className="text-[13px] font-medium text-menu-foreground" aria-live="polite">
          {year}
        </span>
        <YearArrow
          label="Next year"
          disabled={!!bounds.max && year >= yearOf(bounds.max)}
          onClick={() => changeYear(1)}
        >
          <ChevronRight className="h-4 w-4" />
        </YearArrow>
      </div>
      <span className="sr-only" aria-live="polite">
        {anchor ? `From ${monthFullLabel(anchor)}` : ''}
      </span>
      <div
        role="grid"
        aria-label={String(year)}
        className="mt-3 flex flex-col gap-1"
        onKeyDown={onKeyDown}
      >
        {ROWS.map(row => (
          <div role="row" key={row[0]} className="flex gap-1">
            {row.map(number => {
              const month = monthAt(year, number)
              const selected = month >= shown.from && month <= shown.to
              const end = month === shown.from || month === shown.to
              return (
                <div role="gridcell" key={month} aria-selected={selected}>
                  <Button
                    ref={node => {
                      if (node) buttons.current.set(month, node)
                      else buttons.current.delete(month)
                    }}
                    type="button"
                    variant="ghost"
                    size="content"
                    tabIndex={month === focused ? 0 : -1}
                    disabled={!isMonthWithin(month, bounds)}
                    aria-label={monthFullLabel(month)}
                    aria-current={month === current ? 'date' : undefined}
                    className={cn(
                      'h-8 w-14 rounded-md text-[13px] font-normal text-menu-foreground hover:bg-menu-accent hover:text-menu-foreground disabled:opacity-30',
                      month === current &&
                        'font-semibold shadow-[inset_0_0_0_1px_hsl(var(--menu-foreground)/0.35)]',
                      selected && 'bg-menu-accent/70',
                      end &&
                        'bg-brand text-brand-foreground hover:bg-brand hover:text-brand-foreground'
                    )}
                    onClick={() => pick(month)}
                    onFocus={() => setFocused(month)}
                    onMouseEnter={() => anchor && setHovered(month)}
                  >
                    {monthLabel(month, false)}
                  </Button>
                </div>
              )
            })}
          </div>
        ))}
      </div>
    </div>
  )
}

const YearArrow = ({
  label,
  disabled,
  onClick,
  children,
}: {
  label: string
  disabled: boolean
  onClick: () => void
  children: ReactNode
}) => (
  <Button
    type="button"
    variant="ghost"
    size="content"
    aria-label={label}
    disabled={disabled}
    onClick={onClick}
    className="h-7 w-7 rounded-md text-menu-foreground/60 hover:bg-menu-accent hover:text-menu-foreground"
  >
    {children}
  </Button>
)
