import { Activity } from 'lucide-react'
import { describe, expect, it } from 'vitest'

import { getFilteredSidebarItems } from './utils'

import type { NavMainSection } from '@/edition/types'

const section = (
  overrides: Partial<NavMainSection & { counts: Record<string, number> }>
): NavMainSection & { counts: Record<string, number> } => ({
  title: 'Intelligence',
  icon: Activity,
  after: 'Billing',
  items: [],
  counts: {},
  ...overrides,
})

const titles = (items: { title: string }[]) => items.map(item => item.title)

describe('getFilteredSidebarItems', () => {
  it('adds a module section titled like a core folder to that folder, after the entry it names', () => {
    const { mainNav } = getFilteredSidebarItems(
      false,
      () => true,
      [],
      [
        section({
          title: 'Billing',
          items: [{ title: 'Retention', url: 'retention', after: 'Quotes' }],
          counts: { Retention: 2 },
        }),
      ]
    )

    const billing = mainNav.find(item => item.title === 'Billing')
    const items = billing && 'items' in billing ? (billing.items ?? []) : []
    expect(titles(items)).toEqual(['Subscriptions', 'Invoices', 'Quotes', 'Retention'])
    expect(items.find(item => item.title === 'Retention')).toMatchObject({ count: 2 })
    expect(mainNav.filter(item => item.title === 'Billing')).toHaveLength(1)
  })

  it('places other module sections after the core entry they name', () => {
    const { mainNav } = getFilteredSidebarItems(
      false,
      () => true,
      [],
      [section({ items: [{ title: 'Signals', url: 'analytics/signals' }] })]
    )

    expect(titles(mainNav)).toEqual([
      'Home',
      'Customers',
      'Billing',
      'Intelligence',
      'Catalog',
      'Developers',
    ])
  })

  it('opens Developers on the first tab the caller sees and keeps it selected on the others', () => {
    const { mainNav } = getFilteredSidebarItems(
      false,
      () => true,
      [],
      [],
      ['developers/webhooks', 'developers/api-keys', 'workflows']
    )

    expect(mainNav.at(-1)).toMatchObject({
      title: 'Developers',
      url: 'developers/webhooks',
      also: ['developers/api-keys', 'workflows', 'developers'],
    })
  })

  it('leaves Developers out when the caller sees none of its tabs', () => {
    const { mainNav } = getFilteredSidebarItems(false, () => true, [], [], [])

    expect(titles(mainNav)).not.toContain('Developers')
  })

  it('leaves out the module entries the caller may not read', () => {
    const { mainNav } = getFilteredSidebarItems(
      false,
      permission => permission !== 'analytics:read',
      [],
      [
        section({
          items: [
            { title: 'Signals', url: 'analytics/signals' },
            { title: 'Analytics', url: 'analytics', permission: 'analytics:read' },
          ],
        }),
      ]
    )

    const intelligence = mainNav.find(item => item.title === 'Intelligence')
    expect(titles(intelligence && 'items' in intelligence ? (intelligence.items ?? []) : [])).toEqual([
      'Signals',
    ])
  })
})
