import type { Month, MonthRange } from '@/components/monthRange'

/** Where the server serves a finance export's file, for its download token. */
export const financeExportUrl = (apiUri: string, id: string, token: string) =>
  `${apiUri}/files/v1/batch-job/output/${encodeURIComponent(id)}?token=${encodeURIComponent(token)}`

/** The month's last day, as `YYYY-MM-DD`. */
export const lastDayOf = (month: Month) => {
  const days = new Date(Date.UTC(Number(month.slice(0, 4)), Number(month.slice(5, 7)), 0))
  return `${month}-${String(days.getUTCDate()).padStart(2, '0')}`
}

/** The days of the months, first and last included. */
export const daysOf = ({ from, to }: MonthRange) => ({ from: `${from}-01`, to: lastDayOf(to) })

/** The range's last day, or today (UTC, as the server dates it) while that day is still ahead. */
export const asOfDate = (to: Month, now: Date) => {
  const today = now.toISOString().slice(0, 10)
  const last = lastDayOf(to)
  return last < today ? last : today
}
