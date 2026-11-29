import { describe, expect, it } from 'vitest'

import {
  formatCurrency,
  formatMajor,
  formatUsage,
  minorStep,
  parseMinor,
  toMajor,
  toMinor,
} from './numbers'

describe('formatUsage grouping', () => {
  it('groups thousands and caps small (<100) quantities at 4 decimals', () => {
    expect(formatUsage(1234.5)).toBe('1,234.5')
    expect(formatUsage(12.34567)).toBe('12.3457')
  })

  it('caps large (>=100) quantities at 2 decimals', () => {
    expect(formatUsage(123456.789)).toBe('123,456.79')
  })

  it('caps sub-1 quantities at 12 decimals, trimming trailing zeros', () => {
    expect(formatUsage(0.000123456789)).toBe('0.000123456789')
    expect(formatUsage(0.5)).toBe('0.5')
  })
})

describe('formatCurrency precision', () => {
  it('keeps 2-decimal currencies unchanged', () => {
    expect(formatCurrency(12345, 'USD')).toBe('$123.45')
  })

  it('formats a 0-decimal currency (JPY) without dividing by 100', () => {
    expect(formatCurrency(12345, 'JPY')).toBe('¥12,345')
  })

  it('formats a 3-decimal currency (KWD)', () => {
    expect(formatCurrency(12345, 'KWD')).toBe('KWD\u00A012.345')
  })
})

describe('toMinor', () => {
  it('scales by the precision without float error, half away from zero', () => {
    expect(toMinor('1.005', 2)).toBe(101n)
    expect(toMinor('-1.005', 2)).toBe(-101n)
    expect(toMinor('1500', 0)).toBe(1500n)
    expect(toMinor('1.2345', 3)).toBe(1235n)
  })
})

describe('toMajor', () => {
  it("writes minor units at the currency's precision", () => {
    expect(toMajor(1500n, 'JPY')).toBe('1500')
    expect(toMajor(1500n, 'EUR')).toBe('15.00')
    expect(toMajor(12345, 'KWD')).toBe('12.345')
    expect(toMajor(-5n, 'USD')).toBe('-0.05')
  })
})

describe('parseMinor', () => {
  it("reads a typed amount at the currency's precision", () => {
    expect(parseMinor('5000', 'JPY')).toBe(5000n)
    expect(parseMinor('50.5', 'EUR')).toBe(5050n)
    expect(parseMinor(' 1.234 ', 'KWD')).toBe(1234n)
    expect(parseMinor('.5', 'USD')).toBe(50n)
    expect(parseMinor('0.1', 'EUR')).toBe(10n)
  })

  it('refuses what is no decimal', () => {
    expect(parseMinor('', 'EUR')).toBeUndefined()
    expect(parseMinor('abc', 'EUR')).toBeUndefined()
    expect(parseMinor('0x10', 'EUR')).toBeUndefined()
    expect(parseMinor('Infinity', 'EUR')).toBeUndefined()
  })
})

describe('formatMajor', () => {
  it("formats a major amount at the currency's precision", () => {
    expect(formatMajor(1000, 'JPY')).toBe('¥1,000')
    expect(formatMajor('10.125', 'USD')).toBe('$10.13')
    expect(formatMajor(1.2345, 'KWD')).toBe('KWD\u00A01.235')
    expect(formatMajor(Number.NaN, 'USD')).toBe('$0.00')
  })
})

describe('minorStep', () => {
  it("is the currency's smallest amount", () => {
    expect(minorStep('EUR')).toBe('0.01')
    expect(minorStep('JPY')).toBe('1')
    expect(minorStep('KWD')).toBe('0.001')
  })
})
