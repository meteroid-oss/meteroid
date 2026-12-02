import { format } from 'date-fns'

/** A calendar month, as `YYYY-MM`. */
export type Month = string

export type MonthRange = { from: Month; to: Month }

export type MonthBounds = { min?: Month; max?: Month }

export interface MonthRangePreset {
  label: string
  range: (current: Month) => MonthRange
}

/** Months per row of the picker's grid: the step of ArrowUp / ArrowDown. */
export const GRID_COLUMNS = 4

const MONTH = /^\d{4}-(0[1-9]|1[0-2])$/

export const isMonth = (value: string | null | undefined): value is Month =>
  !!value && MONTH.test(value)

const toIndex = (month: Month) => Number(month.slice(0, 4)) * 12 + Number(month.slice(5, 7)) - 1

const fromIndex = (index: number): Month =>
  `${String(Math.floor(index / 12)).padStart(4, '0')}-${String((index % 12) + 1).padStart(2, '0')}`

export const yearOf = (month: Month) => Number(month.slice(0, 4))

/** The month's position in its year, from 0 (January) to 11. */
export const monthNumberOf = (month: Month) => Number(month.slice(5, 7)) - 1

export const monthAt = (year: number, monthNumber: number): Month =>
  fromIndex(year * 12 + monthNumber)

export const monthOf = (date: Date): Month => format(date, 'yyyy-MM')

export const addMonths = (month: Month, count: number): Month => fromIndex(toIndex(month) + count)

export const monthCount = ({ from, to }: MonthRange) => toIndex(to) - toIndex(from) + 1

export const orderRange = (a: Month, b: Month): MonthRange =>
  a <= b ? { from: a, to: b } : { from: b, to: a }

export const sameRange = (a: MonthRange, b: MonthRange) => a.from === b.from && a.to === b.to

export const isMonthWithin = (month: Month, { min, max }: MonthBounds) =>
  (!min || month >= min) && (!max || month <= max)

export const isRangeWithin = (range: MonthRange, bounds: MonthBounds) =>
  isMonthWithin(range.from, bounds) && isMonthWithin(range.to, bounds)

export const clampMonth = (month: Month, { min, max }: MonthBounds): Month =>
  min && month < min ? min : max && month > max ? max : month

/** The part of the range inside the bounds, or null when none of it is. */
export const clampRange = ({ from, to }: MonthRange, { min, max }: MonthBounds) => {
  const start = min && from < min ? min : from
  const end = max && to > max ? max : to
  return start <= end ? { from: start, to: end } : null
}

/** A range read from the URL: both months valid and inside the bounds, else the fallback. */
export const parseMonthRange = (
  from: string | null | undefined,
  to: string | null | undefined,
  fallback: MonthRange,
  bounds: MonthBounds = {}
): MonthRange => {
  if (!isMonth(from) || !isMonth(to)) return fallback
  const range = orderRange(from, to)
  return isRangeWithin(range, bounds) ? range : fallback
}

const labelOf = (month: Month, pattern: string) =>
  format(new Date(yearOf(month), monthNumberOf(month), 1), pattern)

/** "Nov 2026", or "Nov" without the year. */
export const monthLabel = (month: Month, withYear = true) =>
  labelOf(month, withYear ? 'LLL yyyy' : 'LLL')

/** "November 2026". */
export const monthFullLabel = (month: Month) => labelOf(month, 'LLLL yyyy')

/** "Nov 2026", "Sep – Nov 2026", or "Nov 2025 – Jan 2026". */
export const formatMonthRange = ({ from, to }: MonthRange) => {
  if (from === to) return monthLabel(from)
  return `${monthLabel(from, yearOf(from) !== yearOf(to))} – ${monthLabel(to)}`
}

const quarterStart = (month: Month) =>
  monthAt(yearOf(month), Math.floor(monthNumberOf(month) / 3) * 3)

const single = (month: Month): MonthRange => ({ from: month, to: month })

export const MONTH_RANGE_PRESETS: MonthRangePreset[] = [
  { label: 'Last month', range: current => single(addMonths(current, -1)) },
  { label: 'This month', range: single },
  {
    label: 'This quarter',
    range: current => ({ from: quarterStart(current), to: addMonths(quarterStart(current), 2) }),
  },
  {
    label: 'Last quarter',
    range: current => {
      const start = addMonths(quarterStart(current), -3)
      return { from: start, to: addMonths(start, 2) }
    },
  },
  { label: 'Year to date', range: current => ({ from: monthAt(yearOf(current), 0), to: current }) },
  {
    label: 'Last year',
    range: current => ({
      from: monthAt(yearOf(current) - 1, 0),
      to: monthAt(yearOf(current) - 1, 11),
    }),
  },
]

/** A click in the grid: the first picks the start, the second the end, in either order. */
export const pickMonth = (
  anchor: Month | null,
  month: Month
): { anchor: Month | null; range?: MonthRange } =>
  anchor === null ? { anchor: month } : { anchor: null, range: orderRange(anchor, month) }

const KEY_STEPS = new Map<string, number>([
  ['ArrowLeft', -1],
  ['ArrowRight', 1],
  ['ArrowUp', -GRID_COLUMNS],
  ['ArrowDown', GRID_COLUMNS],
  ['PageUp', -12],
  ['PageDown', 12],
])

/** Where a key moves the grid's focus, kept inside the bounds; null for a key it doesn't handle. */
export const moveMonth = (month: Month, key: string, bounds: MonthBounds): Month | null => {
  const step = KEY_STEPS.get(key)
  const target =
    key === 'Home'
      ? monthAt(yearOf(month), 0)
      : key === 'End'
        ? monthAt(yearOf(month), 11)
        : step !== undefined
          ? addMonths(month, step)
          : null
  return target === null ? null : clampMonth(target, bounds)
}
