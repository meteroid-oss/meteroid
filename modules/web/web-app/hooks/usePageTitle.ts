import { useEffect, useSyncExternalStore } from 'react'
import { useMatches } from 'react-router'

type TitleHandle = {
  title?: string | ((match: { params: Record<string, string | undefined> }) => string)
}
type TitleMatch = { handle: unknown; params: Record<string, string | undefined> }

const BASE = 'Meteroid'

// Titles set by what a page renders (e.g. a gate showing the missing page), the latest first.
const overrides: string[] = []
const listeners = new Set<() => void>()
const emit = () => listeners.forEach(listener => listener())
const subscribe = (listener: () => void) => {
  listeners.add(listener)
  return () => listeners.delete(listener)
}
const latestOverride = () => overrides.at(-1)

/** The tab's title: an override, else the deepest route's own, after the app's name. */
export const pageTitle = (matches: TitleMatch[], override?: string) => {
  let resolved = override
  for (let i = matches.length - 1; i >= 0 && !resolved; i--) {
    const handle = matches[i].handle as TitleHandle | undefined
    if (!handle?.title) continue
    resolved =
      typeof handle.title === 'function'
        ? handle.title({ params: matches[i].params })
        : handle.title
  }
  return resolved ? `${resolved} · ${BASE}` : BASE
}

/** While mounted, the tab reads `title`, whatever the route's own title. */
export const usePageTitleOverride = (title: string) => {
  useEffect(() => {
    overrides.push(title)
    emit()
    return () => {
      overrides.splice(overrides.lastIndexOf(title), 1)
      emit()
    }
  }, [title])
}

export const usePageTitle = () => {
  const matches = useMatches()
  const override = useSyncExternalStore(subscribe, latestOverride)

  useEffect(() => {
    document.title = pageTitle(matches, override)
  }, [matches, override])
}
