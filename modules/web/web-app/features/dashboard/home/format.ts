import { differenceInCalendarDays, format, isToday } from 'date-fns'

import { makeFormatter, scaleValue } from '@/components/charts/format'
import { mapDateFromGrpc } from '@/lib/mapping'

import type { Date as DateMessage } from '@/rpc/common/v1/date_pb'

const MINUS = '−'

export type Money = (minor: bigint | number) => string

/** Minor units of `currency`, in its symbol; "—" when the response names no currency. */
export const moneyFormatter = (currency: string): Money => {
  if (!currency) return () => '—'
  const fmt = makeFormatter('currency', currency)
  return minor => fmt(scaleValue('currency', currency, Number(minor)))
}

export const majorUnits = (currency: string, minor: bigint | number): number =>
  currency ? scaleValue('currency', currency, Number(minor)) : Number(minor)

/** "+X", "−X" or the plain zero, with `text` formatting the absolute value. */
export const signed = (value: number, text: (abs: number) => string): string =>
  value > 0 ? `+${text(value)}` : value < 0 ? `${MINUS}${text(-value)}` : text(0)

export const signedMoney = (money: Money, minor: number) => signed(minor, money)

const countFormat = new Intl.NumberFormat(undefined, { maximumFractionDigits: 0 })
const compactFormat = new Intl.NumberFormat(undefined, {
  notation: 'compact',
  maximumFractionDigits: 1,
})
const percentFormat = new Intl.NumberFormat(undefined, { maximumFractionDigits: 1 })

export const formatCount = (n: bigint | number) => countFormat.format(Number(n))

/** A count in a narrow column: 1,204 reads 1.2K. */
export const formatCompactCount = (n: number) =>
  Math.abs(n) >= 1000 ? compactFormat.format(n) : countFormat.format(n)

/** A ratio (0.042) as a signed percent: "+4.2%". */
export const signedPercent = (ratio: number) =>
  signed(ratio * 100, abs => `${percentFormat.format(abs)}%`)

export const plural = (n: number | bigint, one: string, many: string) =>
  Number(n) === 1 ? one : many

export const toDate = (date: DateMessage | undefined) => (date ? mapDateFromGrpc(date) : undefined)

export const shortDay = (date: Date) => format(date, 'MMM d')

/** "Nov 2 – Dec 1"; with the years when the range crosses one. */
export const dayRange = (from: Date, to: Date) =>
  from.getFullYear() === to.getFullYear()
    ? `${shortDay(from)} – ${shortDay(to)}`
    : `${format(from, 'MMM d, yyyy')} – ${format(to, 'MMM d, yyyy')}`

const relative = new Intl.RelativeTimeFormat('en-US', { numeric: 'auto' })

/** "today", "tomorrow", "in 3 days", "9 days ago". */
export const relativeDay = (date: Date, now = new Date()) =>
  relative.format(differenceInCalendarDays(date, now), 'day')

/** A time today ("06:12"), else the day ("Nov 28"). */
export const timeOrDay = (date: Date) => (isToday(date) ? format(date, 'HH:mm') : shortDay(date))

/** Days from `from` to `to`, both included. */
export const daysIncluded = (from: Date, to: Date) => differenceInCalendarDays(to, from) + 1
