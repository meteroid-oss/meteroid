import { describe, expect, it, vi } from 'vitest'

import { addDaysToDay, customerDay, customerDayOf, customerToday, daysBetween } from './customerDay'

describe('customer days', () => {
  // 23:30 UTC on Dec 26: already Dec 27 in Istanbul, still Dec 26 in New York.
  const instant = new Date('2026-12-26T23:30:00Z')

  it('reads an instant as the day it falls on in the customer timezone', () => {
    expect(customerDayOf(instant, 'Europe/Istanbul')).toBe('2026-12-27')
    expect(customerDayOf(instant, 'America/New_York')).toBe('2026-12-26')
    expect(customerDayOf('2026-12-26T23:30:00', 'Asia/Tokyo')).toBe('2026-12-27')
  })

  it('reads days in UTC for a customer without a timezone', () => {
    expect(customerDayOf(instant, '')).toBe('2026-12-26')
    expect(customerDayOf(instant)).toBe('2026-12-26')
  })

  it("takes today from the customer's calendar, not the viewer's", () => {
    vi.useFakeTimers({ now: instant })
    try {
      expect(customerToday('Europe/Istanbul')).toBe('2026-12-27')
      expect(customerToday('Pacific/Honolulu')).toBe('2026-12-26')
    } finally {
      vi.useRealTimers()
    }
  })

  it('reads the days of zones far from UTC and off the hour', () => {
    // Each pair is the last minute of a day and the first of the next: +13, +14, -11, +05:30, +05:45.
    expect(customerDayOf(new Date('2026-12-26T10:59:00Z'), 'Pacific/Tongatapu')).toBe('2026-12-26')
    expect(customerDayOf(new Date('2026-12-26T11:00:00Z'), 'Pacific/Tongatapu')).toBe('2026-12-27')
    expect(customerDayOf(new Date('2026-12-26T09:59:00Z'), 'Pacific/Kiritimati')).toBe('2026-12-26')
    expect(customerDayOf(new Date('2026-12-26T10:00:00Z'), 'Pacific/Kiritimati')).toBe('2026-12-27')
    expect(customerDayOf(new Date('2026-12-26T10:59:00Z'), 'Pacific/Pago_Pago')).toBe('2026-12-25')
    expect(customerDayOf(new Date('2026-12-26T11:00:00Z'), 'Pacific/Pago_Pago')).toBe('2026-12-26')
    expect(customerDayOf(new Date('2026-12-26T18:29:00Z'), 'Asia/Kolkata')).toBe('2026-12-26')
    expect(customerDayOf(new Date('2026-12-26T18:30:00Z'), 'Asia/Kolkata')).toBe('2026-12-27')
    expect(customerDayOf(new Date('2026-12-26T18:14:00Z'), 'Asia/Kathmandu')).toBe('2026-12-26')
    expect(customerDayOf(new Date('2026-12-26T18:15:00Z'), 'Asia/Kathmandu')).toBe('2026-12-27')
  })

  it('starts a day at the local midnight on both sides of a DST change', () => {
    // New York springs forward on Mar 14, 2027: midnight is 05:00 UTC before, 04:00 UTC after.
    expect(customerDayOf(new Date('2027-03-14T04:59:00Z'), 'America/New_York')).toBe('2027-03-13')
    expect(customerDayOf(new Date('2027-03-14T05:00:00Z'), 'America/New_York')).toBe('2027-03-14')
    expect(customerDayOf(new Date('2027-03-15T03:59:00Z'), 'America/New_York')).toBe('2027-03-14')
    expect(customerDayOf(new Date('2027-03-15T04:00:00Z'), 'America/New_York')).toBe('2027-03-15')
  })

  it('reads days in UTC for a zone the browser does not know, rather than failing', () => {
    expect(customerDayOf(instant, 'Mars/Olympus')).toBe('2026-12-26')
  })

  it('counts calendar days across months and DST changes', () => {
    expect(addDaysToDay('2026-12-31', 1)).toBe('2027-01-01')
    expect(addDaysToDay('2027-03-01', -1)).toBe('2027-02-28')
    expect(addDaysToDay('2027-03-13', 1)).toBe('2027-03-14')
    expect(daysBetween('2027-03-13', '2027-03-15')).toBe(2)
    expect(daysBetween('2027-01-10', '2027-01-03')).toBe(-7)
  })

  it("reads a customer's timestamp as written, not in the viewer's timezone", () => {
    // Tokyo's Mar 10 starts at 15:00 UTC on Mar 9: still Mar 9 for a viewer west of Tokyo.
    expect(customerDay('2027-03-10T00:00:00+09:00')).toBe('2027-03-10')
    expect(customerDay('2027-03-10T23:59:59.000-05:00')).toBe('2027-03-10')
    expect(customerDay(undefined)).toBeUndefined()
  })
})
