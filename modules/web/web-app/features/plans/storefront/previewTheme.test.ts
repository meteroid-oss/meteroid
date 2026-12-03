import { describe, expect, it } from 'vitest'

import {
  METEROID_TEAL,
  PREVIEW_ACCENTS,
  accentOf,
  hexToChannels,
  portalSurfaceStyle,
} from '@/features/plans/storefront/previewTheme'
import { BRAND_PRESETS } from '@/pages/portal/experience/theme'

describe('hexToChannels', () => {
  it('reads a hex colour as the HSL channels the app tokens hold', () => {
    expect(hexToChannels('#000000')).toBe('0 0% 0%')
    expect(hexToChannels('#ffffff')).toBe('0 0% 100%')
    expect(hexToChannels('#ff0000')).toBe('0 100% 50%')
    expect(hexToChannels('#0f0')).toBe('120 100% 50%')
  })

  it('round-trips the teal of the info tag', () => {
    // hsl(180 65.8% 54.1%), the dark mode tag-info, rounded through hex.
    const [h, s, l] = hexToChannels(METEROID_TEAL.dark).replace(/%/g, '').split(' ').map(Number)
    expect(h).toBeCloseTo(180, 0)
    expect(s).toBeCloseTo(65.8, 0)
    expect(l).toBeCloseTo(54.1, 0)
  })
})

describe('preview accents', () => {
  it('lists Meteroid teal first, then the portal presets', () => {
    expect(PREVIEW_ACCENTS[0]).toBe(METEROID_TEAL)
    expect(PREVIEW_ACCENTS.slice(1)).toEqual(BRAND_PRESETS)
  })

  it('falls back to Meteroid teal for an unknown key', () => {
    expect(accentOf({ mode: 'dark', accent: 'nope' })).toBe(METEROID_TEAL)
    expect(accentOf({ mode: 'light', accent: BRAND_PRESETS[0].key })).toBe(BRAND_PRESETS[0])
  })
})

describe('portalSurfaceStyle', () => {
  it('puts the accent on the brand tokens and the portal palette on the surface', () => {
    const style = portalSurfaceStyle('#3dd7d7', 'dark') as Record<string, string>
    expect(style['--brand']).toBe(hexToChannels('#3dd7d7'))
    expect(style['--card']).toBe(hexToChannels('#151515'))
    // The popular card's tinted surface is a dark-mode thing only.
    expect(style['--card-spot']).toBeDefined()
    expect((portalSurfaceStyle('#3dd7d7', 'light') as Record<string, string>)['--card-spot']).toBe(
      undefined
    )
  })
})
