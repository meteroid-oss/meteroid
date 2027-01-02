import { dayToPickerDate, parseUtc } from '@/lib/utils/date'

const dayFormatters = new Map<string, Intl.DateTimeFormat>()

const newDayFormatter = (timeZone: string) =>
  new Intl.DateTimeFormat('en-CA', { timeZone, year: 'numeric', month: '2-digit', day: '2-digit' })

// A zone newer than the browser's timezone data reads as UTC rather than breaking the page.
const dayFormatter = (timeZone: string) => {
  let formatter = dayFormatters.get(timeZone)
  if (!formatter) {
    try {
      formatter = newDayFormatter(timeZone)
    } catch {
      formatter = newDayFormatter('UTC')
    }
    dayFormatters.set(timeZone, formatter)
  }
  return formatter
}

// A customer saved before timezones existed, or not loaded yet, bills on UTC days.
const zoneOrUtc = (timeZone?: string) => timeZone || 'UTC'

/** The customer's billing day (yyyy-MM-dd) an instant falls on. */
export const customerDayOf = (instant: Date | string, timeZone?: string): string => {
  const at = typeof instant === 'string' ? parseUtc(instant) : instant
  const parts = dayFormatter(zoneOrUtc(timeZone)).formatToParts(at)
  const part = (type: Intl.DateTimeFormatPartTypes) => parts.find(p => p.type === type)?.value
  return `${part('year')}-${part('month')}-${part('day')}`
}

/** Today (yyyy-MM-dd) on the customer's billing calendar. */
export const customerToday = (timeZone?: string): string => customerDayOf(new Date(), timeZone)

/** The customer's today as a date-picker value. */
export const customerTodayDate = (timeZone?: string): Date =>
  dayToPickerDate(customerToday(timeZone))

/** The yyyy-MM-dd day `days` calendar days after `day`. */
export const addDaysToDay = (day: string, days: number): string => {
  const [year, month, date] = day.split('-').map(Number)
  return new Date(Date.UTC(year, month - 1, date + days)).toISOString().slice(0, 10)
}

/** Calendar days from the yyyy-MM-dd day `from` to `to`; negative when `to` is earlier. */
export const daysBetween = (from: string, to: string): number => {
  const utc = (day: string) => {
    const [year, month, date] = day.split('-').map(Number)
    return Date.UTC(year, month - 1, date)
  }
  return Math.round((utc(to.slice(0, 10)) - utc(from.slice(0, 10))) / 86_400_000)
}

/**
 * The customer's day (yyyy-MM-dd) of a timestamp the server wrote in the customer's timezone:
 * its date part, read as written rather than in the browser's timezone.
 */
export function customerDay(at: string): string
export function customerDay(at: string | undefined): string | undefined
export function customerDay(at: string | undefined): string | undefined {
  return at?.slice(0, 10)
}
