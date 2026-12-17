import { describe, expect, it } from 'vitest'

import { HOSTED_DEPARTURE_PARAM, parseDeparture } from './hostedReturn'
import { returnedUrl } from './hostedTab'

describe('returnedUrl', () => {
  it('reloads the embed as a same-page return, keeping its token and view', () => {
    expect(
      returnedUrl(
        'https://billing.example.com/portal/customer?token=tok_1&embed=payment-methods',
        'ok'
      )
    ).toBe(
      'https://billing.example.com/portal/customer?token=tok_1&embed=payment-methods&hosted_status=ok'
    )
  })

  it('carries the error, and drops one left by an earlier return', () => {
    expect(
      returnedUrl(
        'https://billing.example.com/checkout?token=t&hosted_error=x',
        'failed',
        'declined'
      )
    ).toBe(
      'https://billing.example.com/checkout?token=t&hosted_error=declined&hosted_status=failed'
    )
    expect(
      returnedUrl('https://billing.example.com/checkout?token=t&hosted_error=x', 'processing')
    ).toBe('https://billing.example.com/checkout?token=t&hosted_status=processing')
  })

  it('carries what the embed knew before leaving, so its reload needs no storage', () => {
    const departure = JSON.stringify({ rail: 'card', paymentMethodIds: ['pm_1'], ts: Date.now() })
    const url = new URL(
      returnedUrl(
        'https://billing.example.com/portal/customer?embed=x',
        'processing',
        undefined,
        departure
      )
    )
    expect(parseDeparture(url.searchParams.get(HOSTED_DEPARTURE_PARAM))).toEqual({
      rail: 'card',
      paymentMethodIds: ['pm_1'],
    })
  })
})
