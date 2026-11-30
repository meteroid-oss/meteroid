import { Code, ConnectError } from '@connectrpc/connect'
import { describe, expect, it } from 'vitest'

import { rpcErrorMessage, rpcErrorReason } from './rpcError'

const refused = (message: string) => new ConnectError(message, Code.InvalidArgument)

describe('refusal codes in a message', () => {
  it('reads the code at the start or after a status prefix', () => {
    expect(rpcErrorReason(refused('CREDIT_RULE_DISAGREEMENT: Emails already denies access'))).toBe(
      'credit_rule_disagreement'
    )
    expect(rpcErrorReason(refused('Invalid argument: CREDIT_OVERAGE_UNPRICED: Set a price'))).toBe(
      'credit_overage_unpriced'
    )
    expect(rpcErrorReason(refused('Invalid argument: the code is empty'))).toBeUndefined()
  })

  it('shows the message without the code', () => {
    expect(
      rpcErrorMessage(refused('Invalid argument: CREDIT_UNIT_ARCHIVED: Tokens is archived'), 'x')
    ).toBe('Invalid argument: Tokens is archived')
    expect(rpcErrorMessage(refused('FEATURE_CODE_TAKEN: emails exists'), 'x')).toBe('emails exists')
  })
})
