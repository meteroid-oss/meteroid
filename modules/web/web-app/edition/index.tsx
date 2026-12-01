import { gatesState, lockedFeatures, useFeaturesQuery } from '@/hooks/useEntitlement'
import edition from 'virtual:edition'

import type { ComponentSlots, NavMainSectionState, Slots, WebModule } from '@/edition/types'
import type { ComponentType } from 'react'
import type { RouteObject } from 'react-router'

// Read the edition when called or rendered, never at module load: the edition's modules import
// core, so a core module can load before the edition is initialised.
export const editionId = () => edition.id

export const useModule = (id: string): WebModule | undefined =>
  edition.modules.find(module => module.id === id)

// Typed through `unknown`: a generic key into the slot map builds a union too large for the checker.
export const slotItems = <K extends keyof Slots>(name: K): Slots[K][] => {
  const items: unknown[] = []
  for (const module of edition.modules) {
    const slots = module.slots as Partial<Record<keyof Slots, unknown[]>> | undefined
    items.push(...(slots?.[name] ?? []))
  }
  return items as Slots[K][]
}

export const hasSlot = (name: keyof Slots): boolean => slotItems(name).length > 0

/**
 * Core entries with module items placed after the entry their `after` names; the other items
 * take position `fallback` (default: the end).
 */
export const placeAfter = <T extends { after?: string }>(
  entries: T[],
  items: T[],
  key: (entry: T) => string,
  fallback = entries.length
): T[] => {
  const anchors = new Set(entries.map(key))
  const loose = items.filter(item => item.after === undefined || !anchors.has(item.after))
  return [
    ...entries.flatMap((entry, index) => [
      ...(index === fallback ? loose : []),
      entry,
      ...items.filter(item => item.after === key(entry)),
    ]),
    ...(fallback >= entries.length ? loose : []),
  ]
}

export const editionRootRoutes = (): RouteObject[] =>
  edition.modules.flatMap(module => module.rootRoutes ?? [])

export const editionProtectedRoutes = (): RouteObject[] =>
  edition.modules.flatMap(module => module.protectedRoutes ?? [])

export const editionOrgRoutes = (): RouteObject[] =>
  edition.modules.flatMap(module => module.orgRoutes ?? [])

export const editionTenantRoutes = (): RouteObject[] =>
  edition.modules.flatMap(module => module.tenantRoutes ?? [])

export const editionPortalRoutes = (): RouteObject[] =>
  edition.modules.flatMap(module => module.portalRoutes ?? [])

// The module list is fixed at build time, so each render calls the same hooks in the same order.
export const useVisibleItems = <T extends { useVisible: (ctx: C) => boolean }, C>(
  items: T[],
  ctx: C
): T[] => items.filter(item => item.useVisible(ctx))

/**
 * The modules' main navigation sections, each with what waits on the caller there. Sections of
 * one title are one: the first gives its icon and place, and an entry naming `after` follows it.
 * An entry whose gates are closed is left out; while they load, it shows.
 */
export const useNavMainSections = (): NavMainSectionState[] => {
  const { data, isLoading } = useFeaturesQuery()
  const open = (gates?: string[]) =>
    !gates || isLoading || gatesState(data?.entitlements, gates) === 'open'
  const sections: NavMainSectionState[] = []
  for (const section of slotItems('layout.navMain')) {
    const visible = section.useVisible?.() ?? true
    const counts = section.useCounts?.() ?? {}
    const listed = section.items.filter(item => item.useVisible?.() ?? true)
    if (!visible) continue
    const items = listed.filter(item => open(item.gates))
    const closedUrls = listed.filter(item => !open(item.gates)).map(item => item.url)
    const features = section.features ?? []
    const same = sections.find(other => other.title === section.title)
    if (same) {
      same.items = [...same.items, ...items]
      same.counts = { ...same.counts, ...counts }
      same.overview = same.overview ?? section.overview
      same.features = [...(same.features ?? []), ...features]
      same.closedUrls = [...(same.closedUrls ?? []), ...closedUrls]
    } else {
      sections.push({ ...section, items, counts, features, closedUrls })
    }
  }
  return sections.map(section => ({
    ...section,
    locked:
      !!section.overview &&
      !isLoading &&
      lockedFeatures(data?.entitlements, section.features ?? []).length > 0,
    items: placeChained(section.items).map(({ useVisible: _, ...item }) => item),
  }))
}

/**
 * Each entry after the one its `after` names, also when that one follows another; an entry
 * naming one outside the list keeps its `after` (a core folder's entry, placed by the sidebar).
 */
const placeChained = <T extends { title: string; after?: string }>(items: T[]): T[] => {
  let placed = items.filter(item => item.after === undefined)
  let pending = items.filter(item => item.after !== undefined)
  while (pending.length > 0) {
    const titles = new Set(placed.map(item => item.title))
    const ready = pending.filter(item => titles.has(item.after!))
    if (ready.length === 0) break
    placed = placeAfter(placed, ready, item => item.title).map(item =>
      ready.includes(item) ? { ...item, after: undefined } : item
    )
    pending = pending.filter(item => !ready.includes(item))
  }
  return [...placed, ...pending]
}

/** Renders every component contributed to a component slot. */
export const Slot = <K extends keyof ComponentSlots>({
  name,
  ...props
}: { name: K } & ComponentSlots[K]) => (
  <>
    {(slotItems(name) as unknown as ComponentType<typeof props>[]).map((Component, index) => (
      <Component key={index} {...props} />
    ))}
  </>
)
