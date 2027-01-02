import { afterAll, beforeAll, describe, expect, it } from 'vitest'

import { formatShortDay } from '@/features/subscriptions/utils/dates'
import { mapDatev2 } from '@/lib/mapping'

import { formatDateOnly, parseAndFormatDate, parseCalendarDay } from './date'

describe('date fields', () => {
  const tz = process.env.TZ
  beforeAll(() => {
    process.env.TZ = 'America/Los_Angeles'
  })
  afterAll(() => {
    if (tz === undefined) delete process.env.TZ
    else process.env.TZ = tz
  })

  it('render a yyyy-MM-dd date as that calendar day west of UTC', () => {
    expect(parseAndFormatDate('2026-10-30')).toBe('Oct 30, 2026')
    expect(formatDateOnly('2026-10-30')).toBe('Oct 30, 2026')
  })

  it('read a naive timestamp as UTC', () => {
    process.env.TZ = 'Asia/Tokyo'
    try {
      expect(formatDateOnly('2026-10-30T00:00:00')).toBe('Oct 30, 2026')
      expect(formatShortDay('2026-10-30T00:00:00')).toMatch(/^Oct 30/)
    } finally {
      process.env.TZ = 'America/Los_Angeles'
    }
  })

  it('round-trip a date field through a picker value to the same day', () => {
    for (const zone of ['America/Los_Angeles', 'Asia/Tokyo', 'UTC']) {
      process.env.TZ = zone
      expect(mapDatev2(parseCalendarDay('2027-06-02'))).toBe('2027-06-02')
      // A due day stored as UTC midnight is that day.
      expect(mapDatev2(parseCalendarDay('2027-06-02T00:00:00+00:00'))).toBe('2027-06-02')
      expect(mapDatev2(parseCalendarDay('2027-06-02T00:00:00'))).toBe('2027-06-02')
    }
    process.env.TZ = 'America/Los_Angeles'
  })
})
