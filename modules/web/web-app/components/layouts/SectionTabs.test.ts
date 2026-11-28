import { describe, expect, it } from 'vitest'

import { activeSectionTab, placeChained } from './SectionTabs'

const tabs = [
  { label: 'Inbox', path: 'analytics/signals' },
  { label: 'Rules', path: 'analytics/signals/settings' },
  { label: 'Targets', path: 'analytics/targets' },
]
const base = '/acme/prod'

describe('activeSectionTab', () => {
  it('selects the tab the page is on', () => {
    expect(activeSectionTab(`${base}/analytics/signals`, base, tabs)).toBe('analytics/signals')
  })

  it('prefers the longest path the page is under', () => {
    expect(activeSectionTab(`${base}/analytics/signals/settings/sig_1`, base, tabs)).toBe(
      'analytics/signals/settings'
    )
  })

  it('matches whole path segments only', () => {
    expect(activeSectionTab(`${base}/analytics/targetsx`, base, tabs)).toBeUndefined()
    expect(activeSectionTab(`${base}/analytics/targets/monitors/m_1`, base, tabs)).toBe(
      'analytics/targets'
    )
  })

  it('places a tab after one that is itself placed after another', () => {
    const tab = (label: string, after?: string) => ({ label, path: label, after })
    const placed = placeChained(
      [],
      [tab('Tax', 'Exports'), tab('Exports', 'Books'), tab('Books', 'Targets'), tab('Targets')]
    )
    expect(placed.map(t => t.label)).toEqual(['Targets', 'Books', 'Exports', 'Tax'])
  })
})
