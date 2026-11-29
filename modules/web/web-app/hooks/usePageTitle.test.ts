import { describe, expect, it } from 'vitest'

import { pageTitle } from './usePageTitle'

describe('the tab title', () => {
  const matches = [
    { handle: { title: 'Subscriptions' }, params: {} },
    { handle: { title: 'Rollouts' }, params: {} },
    { handle: undefined, params: {} },
  ]

  it('reads the deepest route’s title', () => {
    expect(pageTitle(matches)).toBe('Rollouts · Meteroid')
    expect(pageTitle([])).toBe('Meteroid')
    expect(
      pageTitle([
        {
          handle: { title: ({ params }: { params: { id?: string } }) => `Plan ${params.id}` },
          params: { id: '7' },
        },
      ])
    ).toBe('Plan 7 · Meteroid')
  })

  it('reads an override first, e.g. a missing page behind a route', () => {
    expect(pageTitle(matches, 'Page not found')).toBe('Page not found · Meteroid')
  })
})
