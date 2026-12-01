import { WebAuthnError, startAuthentication, startRegistration } from '@simplewebauthn/browser'

import type {
  PublicKeyCredentialCreationOptionsJSON,
  PublicKeyCredentialRequestOptionsJSON,
} from '@simplewebauthn/browser'

export { browserSupportsWebAuthn as passkeysSupported } from '@simplewebauthn/browser'
export { browserSupportsWebAuthnAutofill as passkeyAutofillSupported } from '@simplewebauthn/browser'
export { WebAuthnAbortService } from '@simplewebauthn/browser'

export const createPasskey = async (optionsJson: string): Promise<string> => {
  const optionsJSON = JSON.parse(optionsJson) as PublicKeyCredentialCreationOptionsJSON
  return JSON.stringify(await startRegistration({ optionsJSON }))
}

export const getPasskey = async (optionsJson: string, autofill: boolean): Promise<string> => {
  const optionsJSON = JSON.parse(optionsJson) as PublicKeyCredentialRequestOptionsJSON
  return JSON.stringify(await startAuthentication({ optionsJSON, useBrowserAutofill: autofill }))
}

/** The user closed the browser prompt, or another ceremony replaced this one: nothing to report. */
export const isPasskeyCancelled = (err: unknown) =>
  (err instanceof WebAuthnError && err.code === 'ERROR_CEREMONY_ABORTED') ||
  (err instanceof Error && (err.name === 'NotAllowedError' || err.name === 'AbortError'))

export const passkeyErrorMessage = (err: unknown, fallback: string): string => {
  if (err instanceof WebAuthnError && err.code === 'ERROR_AUTHENTICATOR_PREVIOUSLY_REGISTERED') {
    return 'This device already holds a passkey for your account.'
  }
  const raw = (err as { rawMessage?: string })?.rawMessage
  return raw ?? fallback
}

export const defaultPasskeyName = (): string => {
  const ua = navigator.userAgent
  if (/iPhone/.test(ua)) return 'iPhone'
  if (/iPad/.test(ua)) return 'iPad'
  if (/Android/.test(ua)) return 'Android'
  if (/Macintosh/.test(ua)) return 'Mac'
  if (/Windows/.test(ua)) return 'Windows'
  if (/Linux/.test(ua)) return 'Linux'
  return 'Passkey'
}
