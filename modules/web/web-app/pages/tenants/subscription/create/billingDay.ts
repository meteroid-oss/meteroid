import {
  addDays,
  addMonths,
  differenceInCalendarDays,
  format,
  getDate,
  getDaysInMonth,
  setDate,
  startOfMonth,
  subDays,
} from 'date-fns'

/** `anchor` in the month of `month`, or its last day when the month is shorter, as billing does. */
const anchorIn = (month: Date, anchor: number) =>
  setDate(month, Math.min(anchor, getDaysInMonth(month)))

/** The first period from `start` cut short to reach the billing day `anchor`; none when aligned. */
export const shortFirstPeriod = (
  start: Date,
  anchor: number
): { last: Date; days: number } | undefined => {
  const thisMonth = anchorIn(start, anchor)
  if (getDate(thisMonth) === getDate(start)) return undefined
  const next = thisMonth > start ? thisMonth : anchorIn(addMonths(startOfMonth(start), 1), anchor)
  return { last: subDays(next, 1), days: differenceInCalendarDays(next, start) }
}

/** When the second period starts, and whether the first is prorated: "Next: Feb 15 · prorated". */
export const nextPeriodText = (anchor: number | undefined, start: Date | undefined) => {
  if (!start) return undefined
  const short = anchor === undefined ? undefined : shortFirstPeriod(start, anchor)
  const next = short ? addDays(short.last, 1) : addMonths(start, 1)
  return short ? `Next: ${format(next, 'MMM d')} · prorated` : `Next: ${format(next, 'MMM d')}`
}
