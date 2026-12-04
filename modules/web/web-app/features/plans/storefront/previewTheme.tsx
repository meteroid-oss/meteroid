import { cn } from '@md/ui'
import { CSSProperties, ReactNode, useMemo } from 'react'

import { PortalThemeProvider, usePortalConfig } from '@/pages/portal/experience/PortalThemeProvider'
import {
  DEFAULT_THEME,
  type PortalRoundness,
  type PortalThemeMode,
  colorTokens,
  radiusTokens,
  resolveTheme,
} from '@/pages/portal/experience/theme'

/** How the Storefront previews what customers see: an invoicing entity's Branding, or a draft of it. */
export interface PreviewTheme {
  mode: PortalThemeMode
  roundness: PortalRoundness
  /** Hex. */
  accent: string
}

export const DEFAULT_PREVIEW_THEME: PreviewTheme = {
  mode: DEFAULT_THEME.theme,
  roundness: DEFAULT_THEME.roundness,
  accent: DEFAULT_THEME.accent,
}

/** Branding as an invoicing entity stores it. */
export interface BrandingValues {
  brandColor?: string
  portalThemeMode?: string
  portalRoundness?: string
}

const asMode = (v?: string): PortalThemeMode | undefined =>
  v === 'light' || v === 'dark' ? v : undefined
const asRoundness = (v?: string): PortalRoundness | undefined =>
  v === 'Sharp' || v === 'Modern' || v === 'Rounded' ? v : undefined

/** What customers of an entity see, as `resolve_portal_branding`: unset values inherit the
 * default entity's, then the portal's defaults. */
export const resolvePreviewTheme = (
  own?: BrandingValues,
  inherited?: BrandingValues
): PreviewTheme => {
  const resolved = resolveTheme(
    {
      accent: own?.brandColor ?? inherited?.brandColor,
      theme: asMode(own?.portalThemeMode ?? inherited?.portalThemeMode),
      roundness: asRoundness(own?.portalRoundness ?? inherited?.portalRoundness),
    },
    ''
  )
  return { mode: resolved.theme, roundness: resolved.roundness, accent: resolved.accent }
}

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
    forceRoundness={theme.roundness}
    forceAccent={theme.accent}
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
 * card and the portal's frames, drawn with the app's classes, take the customer's colours and
 * roundness. The accent colours the brand fills (the popular card's border, badge and button).
 */
export const portalSurfaceStyle = (
  accent: string,
  mode: PortalThemeMode,
  roundness: PortalRoundness = DEFAULT_THEME.roundness
): CSSProperties => {
  const t = colorTokens(accent, mode)
  const c = (token: string) => hexToChannels(t[token])
  return {
    '--radius': radiusTokens(roundness)['--mtp-r-card'],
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
 * the app's classes in the portal's colours and roundness, in the preview's colour mode.
 */
export const PortalSurface = ({
  className,
  children,
}: {
  className?: string
  children: ReactNode
}) => {
  const { accent, theme, roundness } = usePortalConfig()
  const style = useMemo(
    () => portalSurfaceStyle(accent, theme, roundness),
    [accent, theme, roundness]
  )
  // The mode's class: its other tokens (rings, tooltips) and `dark:` variants follow it.
  return (
    <div className={cn(theme, className)} style={style}>
      {children}
    </div>
  )
}
