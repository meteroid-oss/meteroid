import { describe, expect, it } from 'vitest'

import {
  MONTH_RANGE_PRESETS,
  addMonths,
  clampRange,
  formatMonthRange,
  isMonth,
  monthCount,
  moveMonth,
  orderRange,
  parseMonthRange,
  pickMonth,
} from './monthRange'

const preset = (label: string) => {
  const found = MONTH_RANGE_PRESETS.find(p => p.label === label)
  if (!found) throw new Error(`no preset ${label}`)
  return found
}

describe('months', () => {
  it('reads only YYYY-MM', () => {
    expect(isMonth('2026-11')).toBe(true)
    expect(isMonth('2026-13')).toBe(false)
    expect(isMonth('2026-00')).toBe(false)
    expect(isMonth('2026-1')).toBe(false)
    expect(isMonth('2026-11-01')).toBe(false)
    expect(isMonth(null)).toBe(false)
  })

  it('adds months across years', () => {
    expect(addMonths('2026-01', -1)).toBe('2025-12')
    expect(addMonths('2026-11', 2)).toBe('2027-01')
    expect(addMonths('2026-03', -15)).toBe('2024-12')
  })

  it('counts the months of a range, both ends included', () => {
    expect(monthCount({ from: '2026-11', to: '2026-11' })).toBe(1)
    expect(monthCount({ from: '2025-11', to: '2026-02' })).toBe(4)
  })
})

describe('the presets', () => {
  const range = (label: string, current: string) => preset(label).range(current)

  it('cover last and this month', () => {
    expect(range('Last month', '2026-01')).toEqual({ from: '2025-12', to: '2025-12' })
    expect(range('This month', '2026-11')).toEqual({ from: '2026-11', to: '2026-11' })
  })

  it('cover this and last quarter', () => {
    expect(range('This quarter', '2026-11')).toEqual({ from: '2026-10', to: '2026-12' })
    expect(range('This quarter', '2026-03')).toEqual({ from: '2026-01', to: '2026-03' })
    expect(range('Last quarter', '2026-11')).toEqual({ from: '2026-07', to: '2026-09' })
    expect(range('Last quarter', '2026-02')).toEqual({ from: '2025-10', to: '2025-12' })
  })

  it('cover the year to date and last year', () => {
    expect(range('Year to date', '2026-11')).toEqual({ from: '2026-01', to: '2026-11' })
    expect(range('Last year', '2026-11')).toEqual({ from: '2025-01', to: '2025-12' })
  })

  it('keep to the bounds, or have none of them', () => {
    const bounds = { max: '2026-11' }
    expect(clampRange(range('This quarter', '2026-11'), bounds)).toEqual({
      from: '2026-10',
      to: '2026-11',
    })
    expect(clampRange(range('Last year', '2026-11'), { min: '2026-03' })).toBeNull()
    expect(
      clampRange(range('Year to date', '2026-11'), { min: '2026-03', max: '2026-11' })
    ).toEqual({ from: '2026-03', to: '2026-11' })
  })
})

describe('picking in the grid', () => {
  it('takes a start then an end, in either order', () => {
    const first = pickMonth(null, '2026-09')
    expect(first).toEqual({ anchor: '2026-09' })
    expect(pickMonth(first.anchor, '2026-11')).toEqual({
      anchor: null,
      range: { from: '2026-09', to: '2026-11' },
    })
    expect(pickMonth('2026-11', '2026-02').range).toEqual({ from: '2026-02', to: '2026-11' })
  })

  it('picks one month on a second click of the same month', () => {
    expect(pickMonth('2026-05', '2026-05').range).toEqual({ from: '2026-05', to: '2026-05' })
  })

  it('orders a range', () => {
    expect(orderRange('2026-11', '2025-01')).toEqual({ from: '2025-01', to: '2026-11' })
  })

  it('moves the focus with the keys, inside the bounds', () => {
    const bounds = { min: '2025-03', max: '2026-11' }
    expect(moveMonth('2026-05', 'ArrowRight', bounds)).toBe('2026-06')
    expect(moveMonth('2026-01', 'ArrowLeft', bounds)).toBe('2025-12')
    expect(moveMonth('2026-05', 'ArrowDown', bounds)).toBe('2026-09')
    expect(moveMonth('2026-09', 'ArrowDown', bounds)).toBe('2026-11')
    expect(moveMonth('2025-05', 'ArrowUp', bounds)).toBe('2025-03')
    expect(moveMonth('2026-05', 'PageUp', bounds)).toBe('2025-05')
    expect(moveMonth('2026-05', 'Home', bounds)).toBe('2026-01')
    expect(moveMonth('2026-05', 'End', bounds)).toBe('2026-11')
    expect(moveMonth('2026-05', 'Enter', bounds)).toBeNull()
    expect(moveMonth('2026-05', 'toString', bounds)).toBeNull()
  })
})

describe('the label', () => {
  it('shows the year once when both ends share it', () => {
    expect(formatMonthRange({ from: '2026-11', to: '2026-11' })).toBe('Nov 2026')
    expect(formatMonthRange({ from: '2026-09', to: '2026-11' })).toBe('Sep – Nov 2026')
    expect(formatMonthRange({ from: '2025-11', to: '2026-01' })).toBe('Nov 2025 – Jan 2026')
  })
})

describe('a range from the URL', () => {
  const fallback = { from: '2026-10', to: '2026-10' }
  const bounds = { max: '2026-11' }

  it('keeps valid months, in order', () => {
    expect(parseMonthRange('2026-01', '2026-03', fallback, bounds)).toEqual({
      from: '2026-01',
      to: '2026-03',
    })
    expect(parseMonthRange('2026-03', '2026-01', fallback, bounds)).toEqual({
      from: '2026-01',
      to: '2026-03',
    })
  })

  it('falls back on a bad or out-of-bounds month', () => {
    expect(parseMonthRange('2026-1', '2026-03', fallback, bounds)).toBe(fallback)
    expect(parseMonthRange(null, '2026-03', fallback, bounds)).toBe(fallback)
    expect(parseMonthRange('2026-10', '2027-01', fallback, bounds)).toBe(fallback)
  })
})
