import { create } from '@bufbuild/protobuf'
import { useMutation } from '@connectrpc/connect-query'
import { Button, Form, InputFormField } from '@md/ui'
import { KeyRoundIcon } from 'lucide-react'
import { useEffect, useState } from 'react'
import { useLocation, useNavigate, useSearchParams } from 'react-router'
import { z } from 'zod'

import { getPasskey, isPasskeyCancelled, passkeyErrorMessage } from '@/features/auth/passkey'
import { readRedirectToken } from '@/features/auth/redirectToken'
import { useSession } from '@/features/auth/session'
import { useAutoSubmitOtp } from '@/hooks/useAutoSubmitOtp'
import { useZodForm } from '@/hooks/useZodForm'
import { sameOriginPath } from '@/lib/utils/url'
import { startMfaChallenge, verifyMfa } from '@/rpc/api/users/v1/users-UsersService_connectquery'
import { LoginResponseSchema } from '@/rpc/api/users/v1/users_pb'

const mfaSchema = z.object({
  code: z
    .string()
    .min(6, 'Enter the 6-digit code from your authenticator (or a recovery code).')
    .max(20),
})

type Methods = { totpEnabled: boolean; passkey: boolean }

export const MfaChallengeForm = () => {
  const navigate = useNavigate()
  const [searchParams] = useSearchParams()
  const [, setSession] = useSession()
  const [error, setError] = useState<string>()
  const location = useLocation()
  const [challengeToken] = useState(() => readRedirectToken(location) ?? '')
  const [methods, setMethods] = useState<Methods>()
  const [passkeyPending, setPasskeyPending] = useState(false)

  useEffect(() => {
    if (location.hash) navigate({ search: location.search }, { replace: true })
  }, [location.hash, location.search, navigate])
  const returnUrl = sameOriginPath(searchParams.get('returnUrl'))

  const form = useZodForm({
    schema: mfaSchema,
    defaultValues: { code: '' },
    mode: 'onSubmit',
  })

  const startMut = useMutation(startMfaChallenge)
  const verifyMut = useMutation(verifyMfa, {
    onSuccess: data => {
      setSession(create(LoginResponseSchema, { token: data.token, user: data.user }))
      setTimeout(() => {
        if (returnUrl) {
          navigate(returnUrl)
        } else {
          navigate('/')
        }
      }, 50)
    },
  })

  useEffect(() => {
    if (!challengeToken) return
    startMut
      .mutateAsync({ mfaChallengeToken: challengeToken })
      .then(res => setMethods({ totpEnabled: res.totpEnabled, passkey: !!res.passkeyOptionsJson }))
      .catch(() => setMethods({ totpEnabled: true, passkey: false }))
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [challengeToken])

  // Each attempt takes a fresh ceremony: a failed one is spent.
  const verifyWithPasskey = async () => {
    setError(undefined)
    setPasskeyPending(true)
    try {
      const started = await startMut.mutateAsync({ mfaChallengeToken: challengeToken })
      if (!started.passkeyChallengeId || !started.passkeyOptionsJson) return
      const passkeyCredentialJson = await getPasskey(started.passkeyOptionsJson, false)
      await verifyMut.mutateAsync({
        mfaChallengeToken: challengeToken,
        code: '',
        passkeyChallengeId: started.passkeyChallengeId,
        passkeyCredentialJson,
      })
    } catch (err) {
      if (!isPasskeyCancelled(err)) {
        setError(passkeyErrorMessage(err, 'This passkey could not verify you.'))
      }
    } finally {
      setPasskeyPending(false)
    }
  }

  const onSubmit = (data: z.infer<typeof mfaSchema>) => {
    setError(undefined)
    return verifyMut
      .mutateAsync({
        mfaChallengeToken: challengeToken,
        code: data.code.trim(),
      })
      .catch(err => {
        const raw = err?.rawMessage
        setError(raw ?? 'Invalid code. Try again or use a recovery code.')
      })
  }

  useAutoSubmitOtp(
    form.watch('code'),
    verifyMut.isPending,
    () => void form.handleSubmit(onSubmit)()
  )

  if (!challengeToken) {
    return (
      <div className="text-base text-destructive">
        Missing challenge token. Please{' '}
        <a className="underline" href="/login">
          log in again
        </a>
        .
      </div>
    )
  }

  const totpEnabled = methods?.totpEnabled ?? true

  return (
    <Form {...form}>
      <form onSubmit={form.handleSubmit(onSubmit)}>
        <div className="flex flex-col gap-2">
          {methods?.passkey && (
            <>
              <Button
                variant="primary"
                type="button"
                hasIcon
                disabled={passkeyPending || verifyMut.isPending}
                onClick={() => void verifyWithPasskey()}
              >
                <KeyRoundIcon size={16} />
                {passkeyPending ? 'Verifying…' : 'Use a passkey'}
              </Button>
              <div className="my-2 text-center text-xs text-muted-foreground">or enter a code</div>
            </>
          )}
          <div className="text-muted-foreground text-sm">
            {totpEnabled
              ? 'Enter the 6-digit code from your authenticator app, or one of your one-time recovery codes.'
              : 'Enter one of your one-time recovery codes.'}
          </div>
          <InputFormField
            name="code"
            label={totpEnabled ? 'Authenticator code' : 'Recovery code'}
            control={form.control}
            placeholder={totpEnabled ? '123456' : 'XXXX-XXXX-XXXX'}
            autoComplete="one-time-code"
            autoFocus={!methods?.passkey}
          />
          <Button
            variant={methods?.passkey ? 'secondary' : 'primary'}
            type="submit"
            className="mt-3"
            disabled={!form.formState.isValid || verifyMut.isPending}
          >
            Verify
          </Button>
          {error && <div className="text-sm text-destructive">{error}</div>}
        </div>
      </form>
    </Form>
  )
}
