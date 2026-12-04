import { describe, expect, it } from 'vitest'

import {
  DEFAULT_PREVIEW_THEME,
  hexToChannels,
  portalSurfaceStyle,
  resolvePreviewTheme,
} from '@/features/plans/storefront/previewTheme'
import { DEFAULT_ACCENT, hslToHex } from '@/pages/portal/experience/theme'

describe('hexToChannels', () => {
  it('reads a hex colour as the HSL channels the app tokens hold', () => {
    expect(hexToChannels('#000000')).toBe('0 0% 0%')
    expect(hexToChannels('#ffffff')).toBe('0 0% 100%')
    expect(hexToChannels('#ff0000')).toBe('0 100% 50%')
    expect(hexToChannels('#0f0')).toBe('120 100% 50%')
  })

  it('round-trips an HSL colour through hex', () => {
    const [h, s, l] = hexToChannels(hslToHex('180 65.8% 54.1%'))
      .replace(/%/g, '')
      .split(' ')
      .map(Number)
    expect(h).toBeCloseTo(180, 0)
    expect(s).toBeCloseTo(65.8, 0)
    expect(l).toBeCloseTo(54.1, 0)
  })
})

describe('resolvePreviewTheme', () => {
  it('shows the portal defaults when nothing is set', () => {
    expect(resolvePreviewTheme()).toEqual(DEFAULT_PREVIEW_THEME)
    expect(DEFAULT_PREVIEW_THEME).toEqual({
      mode: 'dark',
      roundness: 'Modern',
      accent: DEFAULT_ACCENT,
    })
  })

  it('inherits only the values the entity leaves unset, as the server does', () => {
    const own = { brandColor: '#112233', portalThemeMode: undefined, portalRoundness: 'Sharp' }
    const inherited = { brandColor: '#445566', portalThemeMode: 'light', portalRoundness: 'Rounded' }
    expect(resolvePreviewTheme(own, inherited)).toEqual({
      mode: 'light',
      roundness: 'Sharp',
      accent: '#112233',
    })
  })

  it('falls back to the defaults for values the portal would not read', () => {
    expect(
      resolvePreviewTheme({ brandColor: 'teal', portalThemeMode: 'dim', portalRoundness: 'Round' })
    ).toEqual(DEFAULT_PREVIEW_THEME)
  })
})

describe('portalSurfaceStyle', () => {
  it('puts the accent on the brand tokens and the portal palette on the surface', () => {
    const style = portalSurfaceStyle('#3dd7d7', 'dark') as Record<string, string>
    expect(style['--brand']).toBe(hexToChannels('#3dd7d7'))
    expect(style['--card']).toBe(hexToChannels('#151515'))
    expect(style['--radius']).toBe('10px')
    // The popular card's tinted surface is a dark-mode thing only.
    expect(style['--card-spot']).toBeDefined()
    expect((portalSurfaceStyle('#3dd7d7', 'light') as Record<string, string>)['--card-spot']).toBe(
      undefined
    )
  })
})
