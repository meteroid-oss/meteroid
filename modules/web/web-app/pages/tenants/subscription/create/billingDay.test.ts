import { describe, expect, it } from 'vitest'

import { nextPeriodText, shortFirstPeriod } from './billingDay'

describe('shortFirstPeriod', () => {
  it('is none when the start is on the billing day', () => {
    expect(shortFirstPeriod(new Date(2027, 0, 15), 15)).toBeUndefined()
    expect(shortFirstPeriod(new Date(2027, 0, 1), 1)).toBeUndefined()
  })

  it('runs to the day before the next billing day', () => {
    const later = shortFirstPeriod(new Date(2027, 0, 10), 15)
    expect(later?.last).toEqual(new Date(2027, 0, 14))
    expect(later?.days).toBe(5)
    const next = shortFirstPeriod(new Date(2027, 0, 20), 15)
    expect(next?.last).toEqual(new Date(2027, 1, 14))
    expect(next?.days).toBe(26)
    const first = shortFirstPeriod(new Date(2027, 0, 15), 1)
    expect(first?.days).toBe(17)
  })

  it('takes a shorter month’s last day for a later billing day', () => {
    expect(shortFirstPeriod(new Date(2027, 1, 28), 31)).toBeUndefined()
    const feb = shortFirstPeriod(new Date(2027, 1, 10), 31)
    expect(feb?.last).toEqual(new Date(2027, 1, 27))
    expect(feb?.days).toBe(18)
  })
})

describe('nextPeriodText', () => {
  it('reads when the second period starts, and whether the first is prorated', () => {
    expect(nextPeriodText(undefined, new Date(2027, 0, 3))).toBe('Next: Feb 3')
    expect(nextPeriodText(15, new Date(2027, 0, 15))).toBe('Next: Feb 15')
    expect(nextPeriodText(15, new Date(2027, 0, 10))).toBe('Next: Jan 15 · prorated')
    expect(nextPeriodText(1, new Date(2027, 0, 15))).toBe('Next: Feb 1 · prorated')
    expect(nextPeriodText(31, new Date(2027, 1, 10))).toBe('Next: Feb 28 · prorated')
  })

  it('is nothing until the start is a date', () => {
    expect(nextPeriodText(15, undefined)).toBeUndefined()
  })
})
