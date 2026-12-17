import { AlertCircle, CheckCircle, Loader2 } from 'lucide-react'
import { useEffect, useState } from 'react'

import { consumeHostedReturn } from '@/features/checkout/utils/hostedReturn'
import { HOSTED_RETURN_MESSAGE } from '@/features/checkout/utils/hostedTab'
import { useForceTheme } from 'providers/ThemeProvider'

import type { HostedReturn } from '@/features/checkout/utils/hostedReturn'

/** The embed that opened this tab, while the browser kept the link to it. */
const openerFrame = (): Window | null => {
  try {
    return window.opener && !window.opener.closed ? (window.opener as Window) : null
  } catch {
    return null
  }
}

const COPY: Record<HostedReturn['status'], { title: string; hint: string }> = {
  ok: { title: 'All done', hint: 'You can close this tab and go back to the page you came from.' },
  processing: {
    title: 'Being confirmed',
    hint: 'You can close this tab: the page you came from updates once it is confirmed.',
  },
  payment_failed: {
    title: 'Payment declined',
    hint: 'Close this tab and try again from the page you came from.',
  },
  abandoned: { title: 'Cancelled', hint: 'Close this tab to go back to the page you came from.' },
  failed: {
    title: 'Something went wrong',
    hint: 'Close this tab and try again from the page you came from.',
  },
}

/**
 * Where a hosted flow opened from an embedded portal returns. The tab has no portal token, so it
 * hands the outcome to the embed, which reloads as if the flow had returned to it, and closes.
 */
export const PortalHostedComplete = () => {
  useForceTheme('light')
  const [ret] = useState<HostedReturn | null>(() => consumeHostedReturn())
  const [handedOver] = useState(() => {
    const opener = openerFrame()
    if (!ret || !opener) return false
    opener.postMessage(
      { type: HOSTED_RETURN_MESSAGE, status: ret.status, error: ret.error },
      window.location.origin
    )
    return true
  })

  useEffect(() => {
    if (handedOver) window.close()
  }, [handedOver])

  const status = ret?.status ?? 'failed'
  const Icon = status === 'ok' ? CheckCircle : status === 'processing' ? Loader2 : AlertCircle
  const tone =
    status === 'ok'
      ? 'text-success'
      : status === 'processing'
        ? 'animate-spin text-muted-foreground'
        : 'text-destructive'

  return (
    <div className="min-h-screen w-full bg-background flex flex-col items-center justify-center px-6 py-12 text-center">
      <div className="w-full max-w-md flex flex-col items-center">
        <Icon className={`h-12 w-12 mb-4 ${tone}`} />
        <h2 className="text-md font-semibold text-foreground mb-2">{COPY[status].title}</h2>
        <p className="text-foreground text-sm">{COPY[status].hint}</p>
      </div>
    </div>
  )
}
