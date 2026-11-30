import { BinaryWriter, WireType } from '@bufbuild/protobuf/wire'
import { Code, ConnectError } from '@connectrpc/connect'
import { describe, expect, it } from 'vitest'

import { rpcErrorMessage, rpcErrorReason } from '@/lib/rpcError'

import { featureErrorField } from './featureErrors'

/** A refusal as the client parses it from the wire: an `ErrorInfo` detail with `reason` and `domain`. */
const refused = (reason: string | undefined, message = 'refused', code = Code.InvalidArgument) => {
  const error = new ConnectError(message, code)
  if (reason !== undefined) {
    const value = new BinaryWriter()
      .tag(2, WireType.LengthDelimited)
      .string('meteroid')
      .tag(1, WireType.LengthDelimited)
      .string(reason)
      .finish()
    error.details.push({ type: 'google.rpc.ErrorInfo', value })
  }
  return error
}

describe('where a refused feature write shows', () => {
  it('puts a choice at the limit the unit or the edition refuses on that choice', () => {
    expect(featureErrorField(refused('credit_rule_disagreement'))).toBe('policy.atLimit')
    expect(featureErrorField(refused('credit_overage_unpriced'))).toBe('policy.atLimit')
    expect(featureErrorField(refused('credit_deny_needs_enterprise'))).toBe('policy.atLimit')
  })

  it('puts an archived or unknown unit on the unit', () => {
    expect(featureErrorField(refused('credit_unit_archived'))).toBe('creditUnitId')
    expect(featureErrorField(refused('credit_unit_not_found'))).toBe('creditUnitId')
  })

  it('puts a taken code on the code', () => {
    expect(featureErrorField(refused('feature_code_taken'))).toBe('code')
  })

  it('shows anything else on the form, whatever its message says', () => {
    expect(featureErrorField(refused(undefined, 'credit unit EMAILS is archived'))).toBe('root')
    expect(featureErrorField(refused('feature_archived'))).toBe('root')
    expect(featureErrorField(refused('constructor'))).toBe('root')
    expect(featureErrorField(new Error('feature_code_taken'))).toBe('root')
  })

  it('reads the refusal code a coded message starts with, and shows the message without it', () => {
    const coded = new ConnectError(
      'CREDIT_RULE_DISAGREEMENT: the features counted from EMAILS credits make the same choice',
      Code.InvalidArgument
    )
    expect(featureErrorField(coded)).toBe('policy.atLimit')
    expect(
      featureErrorField(new ConnectError('FEATURE_CODE_TAKEN: emails', Code.InvalidArgument))
    ).toBe('code')
    expect(
      featureErrorField(
        new ConnectError('CREDIT_DENY_NEEDS_ENTERPRISE: deny access', Code.FailedPrecondition)
      )
    ).toBe('policy.atLimit')
    expect(rpcErrorMessage(coded, 'fallback')).toBe(
      'the features counted from EMAILS credits make the same choice'
    )
    // Prose is never read as a code.
    expect(
      rpcErrorReason(new ConnectError('EMAILS: credit unit is archived', Code.InvalidArgument))
    ).toBeUndefined()
  })

  it('reads a reason only from an ErrorInfo detail', () => {
    const other = new ConnectError('refused', Code.InvalidArgument)
    other.details.push({
      type: 'google.rpc.BadRequest',
      value: new Uint8Array([10, 3, 97, 98, 99]),
    })
    expect(rpcErrorReason(other)).toBeUndefined()
    expect(rpcErrorReason(refused('feature_code_taken'))).toBe('feature_code_taken')
  })
})
