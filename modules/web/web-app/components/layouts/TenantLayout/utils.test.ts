import { Activity } from 'lucide-react'
import { describe, expect, it } from 'vitest'

import { getFilteredSidebarItems } from './utils'

import type { NavMainSectionState } from '@/edition/types'

const section = (overrides: Partial<NavMainSectionState>): NavMainSectionState => ({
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

  it('folds the Developers sections the caller sees out under Developers, in order', () => {
    const { mainNav } = getFilteredSidebarItems(
      false,
      () => true,
      [],
      [],
      [
        { title: 'Webhooks', url: 'developers/webhooks' },
        { title: 'API keys', url: 'developers/api-keys' },
        { title: 'Workflows', url: 'developers/workflows' },
      ]
    )

    const developers = mainNav.at(-1)
    expect(developers).toMatchObject({ title: 'Developers', also: ['developers'] })
    expect(developers && 'url' in developers ? developers.url : undefined).toBeUndefined()
    const items = developers && 'items' in developers ? (developers.items ?? []) : []
    expect(items.map(item => [item.title, item.url])).toEqual([
      ['Webhooks', 'developers/webhooks'],
      ['API keys', 'developers/api-keys'],
      ['Workflows', 'developers/workflows'],
    ])
  })

  it('lists Events, Webhooks and API keys under Developers by default', () => {
    const { mainNav } = getFilteredSidebarItems(false)

    const developers = mainNav.find(item => item.title === 'Developers')
    const items = developers && 'items' in developers ? (developers.items ?? []) : []
    expect(titles(items)).toEqual(['Events', 'Webhooks', 'API keys'])
  })

  it('leaves Developers out when the caller sees none of its sections', () => {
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

  it('ends a section with locked features on More, its overview', () => {
    const { mainNav } = getFilteredSidebarItems(
      false,
      () => true,
      [],
      [
        section({
          items: [{ title: 'Signals', url: 'analytics/signals' }],
          overview: 'intelligence/more',
          locked: true,
          closedUrls: ['analytics/sql'],
        }),
      ]
    )

    const intelligence = mainNav.find(item => item.title === 'Intelligence')
    const items = intelligence && 'items' in intelligence ? (intelligence.items ?? []) : []
    expect(titles(items)).toEqual(['Signals', 'More'])
    expect(items.at(-1)).toMatchObject({ url: 'intelligence/more', also: ['analytics/sql'] })
  })

  it('makes a section with no open entry left the single link to its overview', () => {
    const { mainNav } = getFilteredSidebarItems(
      false,
      () => true,
      [],
      [section({ items: [], overview: 'intelligence/more', locked: true })]
    )

    expect(mainNav.find(item => item.title === 'Intelligence')).toMatchObject({
      url: 'intelligence/more',
    })
  })

  it('places a section after the module section it names', () => {
    const { mainNav } = getFilteredSidebarItems(
      false,
      () => true,
      [],
      [
        section({
          title: 'Finance',
          after: 'Intelligence',
          items: [{ title: 'Exports', url: 'finance/exports' }],
        }),
        section({ items: [{ title: 'Signals', url: 'analytics/signals' }] }),
      ]
    )

    expect(titles(mainNav)).toEqual([
      'Home',
      'Customers',
      'Billing',
      'Intelligence',
      'Finance',
      'Catalog',
      'Developers',
    ])
  })

  it('shows Settings to a holder of any of its areas or of governance, and only then', () => {
    const settingsShown = (held: string[]) =>
      titles(getFilteredSidebarItems(false, code => held.includes(code)).navSecondary).includes(
        'Settings'
      )

    expect(settingsShown([])).toBe(false)
    expect(settingsShown(['customers:read', 'billing:invoices:read'])).toBe(false)
    expect(settingsShown(['policies:read'])).toBe(true)
    expect(settingsShown(['developers:read'])).toBe(true)
    expect(settingsShown(['billing:settings:read'])).toBe(true)
    expect(settingsShown(['organization:manage'])).toBe(true)
  })
})
