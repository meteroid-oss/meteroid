import { Code, ConnectError } from '@connectrpc/connect'
import { describe, expect, it } from 'vitest'

import { attemptPayload, nextCreditAttempt, settleCreditAttempt } from './creditAttempt'

const keys = () => {
  let n = 0
  return () => `key-${++n}`
}

describe('nextCreditAttempt', () => {
  it('retries the same request under the same key', () => {
    const newKey = keys()
    const first = nextCreditAttempt(undefined, 'p1', newKey)
    if (!('attempt' in first)) throw new Error('expected an attempt')
    const declined = settleCreditAttempt(
      first.attempt,
      new ConnectError('Your card was declined.', Code.FailedPrecondition)
    )
    const retry = nextCreditAttempt(declined, 'p1', newKey)
    expect(retry).toEqual({ attempt: { ...first.attempt, outcome: 'sent' } })
  })

  it('gives a changed request a new key once the last one was refused', () => {
    const newKey = keys()
    const first = nextCreditAttempt(undefined, 'p1', newKey)
    if (!('attempt' in first)) throw new Error('expected an attempt')
    const refused = settleCreditAttempt(
      first.attempt,
      new ConnectError('declined', Code.FailedPrecondition)
    )
    expect(nextCreditAttempt(refused, 'p2', newKey)).toEqual({
      attempt: { key: 'key-2', payload: 'p2', outcome: 'sent' },
    })
  })

  it('refuses a changed request after an unknown outcome: it could charge twice', () => {
    const newKey = keys()
    const first = nextCreditAttempt(undefined, 'p1', newKey)
    if (!('attempt' in first)) throw new Error('expected an attempt')
    for (const code of [Code.Unavailable, Code.Internal, Code.DeadlineExceeded, Code.Unknown]) {
      const unknown = settleCreditAttempt(first.attempt, new ConnectError('lost', code))
      expect(nextCreditAttempt(unknown, 'p2', newKey)).toEqual({ blocked: true })
      expect(nextCreditAttempt(unknown, 'p1', newKey)).toEqual({
        attempt: { ...first.attempt, outcome: 'sent' },
      })
    }
  })
})

describe('attemptPayload', () => {
  it('is stable across key order and serializes amounts', () => {
    expect(attemptPayload({ amount: 100n, months: 3 })).toBe(
      attemptPayload({ months: 3, amount: 100n })
    )
    expect(attemptPayload({ amount: 100n })).not.toBe(attemptPayload({ amount: 101n }))
  })
})
