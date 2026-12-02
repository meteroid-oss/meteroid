import { describe, expect, it } from 'vitest'

import { asOfDate, daysOf, financeExportUrl, lastDayOf } from './financeExports'

describe('finance exports', () => {
  it('links the file with its token encoded', () => {
    expect(financeExportUrl('https://api.test', 'job_1', 'a.b+c/d')).toBe(
      'https://api.test/files/v1/batch-job/output/job_1?token=a.b%2Bc%2Fd'
    )
  })

  it('ends a month on its last day', () => {
    expect(lastDayOf('2026-01')).toBe('2026-01-31')
    expect(lastDayOf('2026-02')).toBe('2026-02-28')
    expect(lastDayOf('2028-02')).toBe('2028-02-29')
    expect(lastDayOf('2026-04')).toBe('2026-04-30')
    expect(lastDayOf('2026-12')).toBe('2026-12-31')
  })

  it('spans the months from the first day of the first to the last day of the last', () => {
    expect(daysOf({ from: '2026-01', to: '2026-03' })).toEqual({
      from: '2026-01-01',
      to: '2026-03-31',
    })
  })

  it('ages receivables at the end of the range, or today while the range runs on', () => {
    const now = new Date('2026-12-02T10:00:00Z')
    expect(asOfDate('2026-11', now)).toBe('2026-11-30')
    expect(asOfDate('2026-12', now)).toBe('2026-12-02')
    expect(asOfDate('2026-12', new Date('2026-12-31T23:30:00Z'))).toBe('2026-12-31')
  })
})
