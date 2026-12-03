import { cn } from '@md/ui'
import { CSSProperties, ReactNode, useMemo } from 'react'

import { PortalThemeProvider, usePortalConfig } from '@/pages/portal/experience/PortalThemeProvider'
import {
  BRAND_PRESETS,
  type PortalBrandPreset,
  type PortalThemeMode,
  colorTokens,
  hslToHex,
} from '@/pages/portal/experience/theme'

/** How the Storefront previews what customers see: a colour mode and an accent. */
export interface PreviewTheme {
  mode: PortalThemeMode
  /** A key of `PREVIEW_ACCENTS`. */
  accent: string
}

/**
 * The app's own teal (the info tag's, per mode): the preview's accent until a brand colour is
 * set in Settings. Only the preview defaults to it; the portal keeps its own default.
 */
export const METEROID_TEAL: PortalBrandPreset = {
  key: 'meteroid-teal',
  label: 'Meteroid teal',
  light: hslToHex('180 75% 27%'),
  dark: hslToHex('180 65.8% 54.1%'),
}

/** The accents the preview can show: Meteroid teal, then the portal's presets. */
export const PREVIEW_ACCENTS: PortalBrandPreset[] = [METEROID_TEAL, ...BRAND_PRESETS]

export const accentOf = (theme: PreviewTheme): PortalBrandPreset =>
  PREVIEW_ACCENTS.find(preset => preset.key === theme.accent) ?? METEROID_TEAL

/**
 * The portal theme for a preview, forced to `theme`: bare (no box or background behind it), and
 * the app's text, so what is outside the customer's surfaces reads as the app.
 */
export const PreviewScope = ({
  theme,
  className,
  children,
}: {
  theme: PreviewTheme
  className?: string
  children: ReactNode
}) => (
  <PortalThemeProvider
    bare
    forceTheme={theme.mode}
    forceAccent={accentOf(theme)[theme.mode]}
    // Previews ignore the URL's overrides: those are the portal's own.
    search=""
    className={className}
    style={{
      color: 'inherit',
      fontFamily: 'inherit',
      fontSize: 'inherit',
      letterSpacing: 'inherit',
    }}
  >
    {children}
  </PortalThemeProvider>
)

/** `#3dd7d7` → `180 66% 54%`: the app's colour tokens are HSL channels. */
export const hexToChannels = (hex: string): string => {
  let s = hex.replace('#', '')
  if (s.length === 3)
    s = s
      .split('')
      .map(c => c + c)
      .join('')
  const [r, g, b] = [0, 2, 4].map(i => parseInt(s.slice(i, i + 2), 16) / 255)
  const max = Math.max(r, g, b)
  const min = Math.min(r, g, b)
  const l = (max + min) / 2
  const d = max - min
  let h = 0
  let sat = 0
  if (d !== 0) {
    sat = d / (1 - Math.abs(2 * l - 1))
    h = max === r ? ((g - b) / d) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4
    h *= 60
    if (h < 0) h += 360
  }
  const round = (n: number) => Math.round(n * 10) / 10
  return `${round(h)} ${round(sat * 100)}% ${round(l * 100)}%`
}

/**
 * The app's tokens a surface inside the preview reads, from the portal's palette: so the pricing
 * card and the portal's frames, drawn with the app's classes, take the customer's colours. The
 * accent colours the brand fills (the popular card's border, badge and button, an upgrade).
 */
export const portalSurfaceStyle = (accent: string, mode: PortalThemeMode): CSSProperties => {
  const t = colorTokens(accent, mode)
  const c = (token: string) => hexToChannels(t[token])
  return {
    '--card': c('--mtp-surface'),
    '--card-table': c('--mtp-surface'),
    '--contained': t['--mtp-surface'],
    '--popover': c('--mtp-surface'),
    '--background': c('--mtp-bg'),
    '--foreground': c('--mtp-text'),
    '--card-foreground': c('--mtp-text'),
    '--muted-foreground': c('--mtp-text-2'),
    '--faint-foreground': c('--mtp-text-3'),
    '--secondary': c('--mtp-surface-2'),
    '--secondary-foreground': c('--mtp-text'),
    '--accent': c('--mtp-surface-2'),
    '--accent-foreground': c('--mtp-text'),
    '--brand': c('--mtp-accent'),
    '--brand-foreground': c('--mtp-on-accent'),
    '--success': c('--mtp-text-2'),
    '--tag-info': c('--mtp-accent-ink'),
    '--tag-info-bg': c('--mtp-accent-weak'),
    '--tag-neutral': c('--mtp-accent-ink'),
    '--tag-neutral-bg': c('--mtp-accent-weak'),
    // The popular card: a brand-tinted surface in dark, the plain one in light.
    ...(mode === 'dark' ? { '--card-spot': c('--mtp-spot') } : {}),
    color: 'hsl(var(--foreground))',
  } as CSSProperties
}

/**
 * A surface the customer sees (the pricing cards, the portal's frames), inside a `PreviewScope`:
 * the app's classes in the portal's colours, in the preview's colour mode.
 */
export const PortalSurface = ({
  className,
  children,
}: {
  className?: string
  children: ReactNode
}) => {
  const { accent, theme } = usePortalConfig()
  const style = useMemo(() => portalSurfaceStyle(accent, theme), [accent, theme])
  // The mode's class: its other tokens (rings, tooltips) and `dark:` variants follow it.
  return (
    <div className={cn(theme, className)} style={style}>
      {children}
    </div>
  )
}
