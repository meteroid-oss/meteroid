import { describe, expect, it } from 'vitest'

import { canonicalZone, canonicalZones, offsetLabel, timezoneOptions } from './timezones'

describe('timezone options', () => {
  it('list a zone once, under the name the server stores', () => {
    const zones = canonicalZones(['Asia/Calcutta', 'Asia/Kolkata', 'Europe/Kiev', 'Europe/Paris'])
    expect(zones).toEqual(['UTC', 'Asia/Kolkata', 'Europe/Kyiv', 'Europe/Paris'])
    expect(canonicalZone('America/Buenos_Aires')).toBe('America/Argentina/Buenos_Aires')
    expect(canonicalZone('Asia/Saigon')).toBe('Asia/Ho_Chi_Minh')
    expect(canonicalZone('Europe/Oslo')).toBe('Europe/Oslo')
  })

  it('offer UTC under one name and no fixed offset', () => {
    const zones = canonicalZones(['Etc/GMT+3', 'Etc/UTC', 'GMT', 'Zulu', 'Europe/Istanbul'])
    expect(zones).toEqual(['UTC', 'Europe/Istanbul'])
    expect(canonicalZone('Etc/Greenwich')).toBe('UTC')
  })

  it('always offer the current value', () => {
    const known = ['Asia/Calcutta', 'Europe/Paris']
    const values = (value?: string) => timezoneOptions(known, value).map(o => o.value)
    expect(values('Asia/Kolkata')).toEqual(['UTC', 'Asia/Kolkata', 'Europe/Paris'])
    // A legacy name stored before selects the zone it links to, listed once.
    expect(values('Asia/Calcutta')).toEqual(['UTC', 'Asia/Calcutta', 'Europe/Paris'])
    expect(values('America/Chicago')).toEqual([
      'America/Chicago',
      'UTC',
      'Asia/Kolkata',
      'Europe/Paris',
    ])
  })

  it('show standard and summer offsets for a zone that changes its clocks', () => {
    const at = new Date('2026-12-26T00:00:00Z')
    expect(offsetLabel('UTC', at)).toBe('UTC')
    expect(offsetLabel('Asia/Kolkata', at)).toBe('UTC+5:30')
    expect(offsetLabel('Europe/Paris', at)).toBe('UTC+1/+2')
    expect(offsetLabel('Europe/London', at)).toBe('UTC+0/+1')
    expect(offsetLabel('America/New_York', at)).toBe('UTC-5/-4')
    expect(offsetLabel('Australia/Sydney', at)).toBe('UTC+10/+11')
  })
})
