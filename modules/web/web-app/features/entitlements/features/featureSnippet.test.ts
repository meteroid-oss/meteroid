import { describe, expect, it } from 'vitest'

import { featureSnippet } from './featureSnippet'

const snippet = (countedBy: 'EVENTS' | 'APP' | 'CREDITS') =>
  featureSnippet({ code: 'emails', kind: 'LIMIT', countedBy, baseUrl: 'https://api.example.com' })

describe('the check snippet of a limit', () => {
  it('requests credits when counted from a credit balance', () => {
    const credits = snippet('CREDITS')
    expect(credits).toContain('requested: String(credits),')
    expect(credits).not.toContain('current_count')
    expect(credits).toContain('const { allowed, remaining } = await res.json()')
  })

  it('requests one unit otherwise', () => {
    expect(snippet('EVENTS')).toContain(`requested: '1',`)
    expect(snippet('APP')).toContain('current_count: String(currentCount),')
  })
})
