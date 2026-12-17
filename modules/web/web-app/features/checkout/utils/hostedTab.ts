import {
  HOSTED_DEPARTURE_PARAM,
  HOSTED_STATUS_PARAM,
  isEmbeddedPortal,
  pendingDeparture,
} from './hostedReturn'

/** Posted by `/portal/hosted-complete` to the frame that opened the hosted flow. */
export const HOSTED_RETURN_MESSAGE = 'meteroid:hosted-return'

export class HostedTabBlockedError extends Error {
  constructor() {
    super('Your browser blocked the new tab. Allow pop-ups for this page and try again.')
  }
}

let reserved: Window | null = null

/**
 * A browser only opens a tab from the click itself, so an embedded portal opens it here, before
 * the request that returns the provider's URL. Outside an embed it does nothing.
 */
export const withHostedTab = async <T>(start: () => Promise<T>): Promise<T> => {
  if (isEmbeddedPortal() && (!reserved || reserved.closed)) reserved = window.open('', '_blank')
  try {
    return await start()
  } finally {
    // Left unused: the flow failed, or completed without the provider's page.
    reserved?.close()
    reserved = null
  }
}

/** The outcome as a same-page return carries it, so the page's own return handling runs. */
export const returnedUrl = (
  href: string,
  status: string,
  error?: string,
  departure?: string | null
): string => {
  const url = new URL(href)
  url.searchParams.set(HOSTED_STATUS_PARAM, status)
  if (error) url.searchParams.set('hosted_error', error)
  else url.searchParams.delete('hosted_error')
  if (departure) url.searchParams.set(HOSTED_DEPARTURE_PARAM, departure)
  else url.searchParams.delete(HOSTED_DEPARTURE_PARAM)
  return url.toString()
}

/**
 * When the tab reports back, or is found closed without a word (its opener link cut, or it ended
 * on the merchant's page), this frame reloads as if the flow had returned to it: `processing`
 * makes the page check the outcome itself.
 */
const followTab = (tab: Window) => {
  const finish = (status: string, error?: string) => {
    window.removeEventListener('message', onMessage)
    document.removeEventListener('visibilitychange', onVisible)
    window.location.replace(returnedUrl(window.location.href, status, error, pendingDeparture()))
  }
  const onMessage = (event: MessageEvent) => {
    if (event.origin !== window.location.origin || event.source !== tab) return
    const data = event.data as { type?: unknown; status?: unknown; error?: unknown } | null
    if (data?.type !== HOSTED_RETURN_MESSAGE || typeof data.status !== 'string') return
    finish(data.status, typeof data.error === 'string' ? data.error : undefined)
  }
  const onVisible = () => {
    if (document.visibilityState === 'visible' && tab.closed) finish('processing')
  }
  window.addEventListener('message', onMessage)
  document.addEventListener('visibilitychange', onVisible)
}

/**
 * Sends the customer to a provider's page: in place, or from an embed in a new tab it follows.
 * `follow: false` for a flow ending on its own page rather than coming back.
 */
export const goToHostedPage = (url: string, { follow = true } = {}) => {
  if (!isEmbeddedPortal()) {
    window.location.href = url
    return
  }
  const tab = reserved && !reserved.closed ? reserved : window.open('', '_blank')
  reserved = null
  if (!tab) throw new HostedTabBlockedError()
  // Only a followed tab needs its link back to this frame; the provider's pages could use it too.
  if (!follow) tab.opener = null
  tab.location.href = url
  if (follow) followTab(tab)
}

/** A link to a provider's page: an embed follows it in a new tab, like `goToHostedPage`. */
export const hostedLinkClick =
  (onBeforeRedirect?: () => void) =>
  (event: { preventDefault: () => void; currentTarget: HTMLAnchorElement }) => {
    onBeforeRedirect?.()
    if (!isEmbeddedPortal()) return
    event.preventDefault()
    goToHostedPage(event.currentTarget.href)
  }
