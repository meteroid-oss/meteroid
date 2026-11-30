import { BinaryReader, WireType } from '@bufbuild/protobuf/wire'
import { ConnectError } from '@connectrpc/connect'

// A coded refusal's message reads `<CODE>: <message>` (meteroid-grpc-mapping `errors::coded`).
// Also after a status prefix: `Invalid argument: CODE: message`.
const REFUSAL_CODE = /(^|: )([A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+): /

/** The server's own reason for a failed call, without the "[code]" and refusal code prefixes, else `fallback`. */
export const rpcErrorMessage = (error: unknown, fallback: string): string => {
  if (error instanceof ConnectError) return error.rawMessage.replace(REFUSAL_CODE, '$1') || fallback
  if (error instanceof Error)
    return error.message.replace(/^\[[a-z_]+\]\s*/i, '').replace(REFUSAL_CODE, '$1') || fallback
  return fallback
}

const ERROR_INFO = 'google.rpc.ErrorInfo'

// `google.rpc.ErrorInfo.reason` is field 1; the web app has no generated google.rpc types.
const errorInfoReason = (bytes: Uint8Array): string | undefined => {
  try {
    const reader = new BinaryReader(bytes)
    while (reader.pos < reader.len) {
      const [field, wireType] = reader.tag()
      if (field === 1 && wireType === WireType.LengthDelimited) return reader.string()
      reader.skip(wireType)
    }
  } catch {
    return undefined
  }
  return undefined
}

/**
 * The machine-readable reason of a refused call, lower case (`credit_unit_archived`): an
 * `ErrorInfo.reason` detail, else the refusal code its message starts with.
 */
export const rpcErrorReason = (error: unknown): string | undefined => {
  if (!(error instanceof ConnectError)) return undefined
  const reason = errorInfoOf(error)
  if (reason) return reason.toLowerCase()
  return REFUSAL_CODE.exec(error.rawMessage)?.[2].toLowerCase()
}

const errorInfoOf = (error: ConnectError): string | undefined => {
  for (const detail of error.details) {
    if ('desc' in detail) {
      if (detail.desc.typeName !== ERROR_INFO) continue
      const reason = (detail.value as { reason?: unknown }).reason
      if (typeof reason === 'string' && reason) return reason
      continue
    }
    if (detail.type !== ERROR_INFO) continue
    const reason = errorInfoReason(detail.value)
    if (reason) return reason
  }
  return undefined
}
