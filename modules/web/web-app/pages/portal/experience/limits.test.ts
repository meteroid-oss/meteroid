import { create } from '@bufbuild/protobuf'
import { describe, expect, it } from 'vitest'

import { ProductRefSchema } from '@/rpc/api/entitlements/v1/models_pb'
import { CreditLimitStatusSchema, UsageLimitStatusSchema } from '@/rpc/portal/customer/v1/models_pb'

import {
  billedPastBalance,
  creditExhaustedCopy,
  creditLimitReading,
  creditsLeft,
  limitSections,
  limitWindow,
} from './limits'

const limit = (id: string, product?: { id: string; name: string }) =>
  create(UsageLimitStatusSchema, {
    id,
    name: id,
    limit: '100',
    product: product && create(ProductRefSchema, product),
  })

const api = { id: 'p-api', name: 'API' }
const storage = { id: 'p-storage', name: 'Storage' }

describe('limitWindow', () => {
  it("reads the window from the customer's days, whatever the clocks did", () => {
    // New York's March window: 30 days and 23 hours of instants, one month of days.
    const march = create(UsageLimitStatusSchema, {
      windowStart: '2027-03-01T00:00:00+00:00',
      resetsAt: '2027-04-01T00:00:00+00:00',
    })
    expect(limitWindow(march)).toBe('Monthly')
    const day = create(UsageLimitStatusSchema, {
      windowStart: '2027-03-14T00:00:00+00:00',
      resetsAt: '2027-03-15T00:00:00+00:00',
    })
    expect(limitWindow(day)).toBe('Daily')
    expect(limitWindow(create(UsageLimitStatusSchema, {}))).toBeUndefined()
  })
})

describe('limitSections', () => {
  it('heads the limits of each product, tenant-wide ones last', () => {
    const sections = limitSections([
      limit('a'),
      limit('b', storage),
      limit('c', api),
      limit('d', storage),
    ])
    expect(sections.map(s => s.heading)).toEqual(['API · 1', 'Storage · 2', 'All products · 1'])
    expect(sections.map(s => s.limits.map(l => l.id))).toEqual([['c'], ['b', 'd'], ['a']])
  })

  it('keeps one unheaded group when every limit has the same product', () => {
    const sections = limitSections([limit('b', api), limit('a', api)])
    expect(sections).toHaveLength(1)
    expect(sections[0].heading).toBeUndefined()
    expect(sections[0].limits.map(l => l.id)).toEqual(['b', 'a'])
  })

  it('keeps one unheaded group when no limit has a product', () => {
    const sections = limitSections([limit('a'), limit('b')])
    expect(sections).toEqual([{ key: '', limits: sections[0].limits }])
    expect(sections[0].heading).toBeUndefined()
  })
})

type Flags = {
  exhausted?: boolean
  billedPastZero?: boolean
  overageCapped?: boolean
  warning?: boolean
}

const creditLimit = (remaining: string, init: Flags = {}) =>
  create(CreditLimitStatusSchema, {
    id: 'feat_1',
    name: 'Emails',
    remaining,
    unitName: 'Email credit',
    unitPluralName: 'Email credits',
    ...init,
  })

describe('a limit counted from a credit balance', () => {
  it('reads what is left in the unit', () => {
    expect(creditsLeft(creditLimit('1200'))).toBe('1,200 Email credits left')
    expect(creditsLeft(creditLimit('1'))).toBe('1 Email credit left')
    expect(creditsLeft(creditLimit('0'))).toBe('0 Email credits left')
  })

  it('names the unit to add once exhausted', () => {
    expect(creditExhaustedCopy(creditLimit('0'))).toEqual({
      title: 'No Email credits left',
      text: 'Emails is unavailable until you add Email credits.',
    })
  })
})

describe('a credit limit under allow overage', () => {
  it('reads billed at zero, not used up', () => {
    const atZero = creditLimit('0', { billedPastZero: true, warning: true })
    expect(billedPastBalance(atZero)).toBe(true)
    expect(creditLimitReading(atZero)).toEqual({ text: 'Overage billed', tone: 'warn' })
  })

  it('says the overage is billed only up to a limit when a plan caps it', () => {
    const capped = creditLimit('0', { billedPastZero: true, overageCapped: true, warning: true })
    expect(billedPastBalance(capped)).toBe(true)
    expect(creditLimitReading(capped)).toEqual({
      text: 'Overage billed up to a limit',
      tone: 'warn',
    })
    const cappedLeft = creditLimit('40', { billedPastZero: true, overageCapped: true })
    expect(creditLimitReading(cappedLeft)).toEqual({
      text: '40 Email credits left',
      tone: 'default',
    })
  })

  it('reads the credits left while some are', () => {
    const left = creditLimit('40', { billedPastZero: true, warning: true })
    expect(billedPastBalance(left)).toBe(false)
    expect(creditLimitReading(left)).toEqual({ text: '40 Email credits left', tone: 'warn' })
  })

  it('stays refused when it denies access at zero', () => {
    const refused = creditLimit('0', { exhausted: true, warning: true })
    expect(billedPastBalance(refused)).toBe(false)
    expect(creditLimitReading(refused)).toEqual({ text: '0 Email credits left', tone: 'danger' })
    expect(creditLimitReading(creditLimit('900'))).toEqual({
      text: '900 Email credits left',
      tone: 'default',
    })
  })
})
