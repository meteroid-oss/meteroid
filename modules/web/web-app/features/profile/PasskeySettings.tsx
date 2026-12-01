import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  Form,
  InputFormField,
  Modal,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { format, formatDistanceToNow } from 'date-fns'
import { KeyRoundIcon, MoreHorizontalIcon } from 'lucide-react'
import { useState } from 'react'
import { toast } from 'sonner'
import { z } from 'zod'

import {
  createPasskey,
  defaultPasskeyName,
  isPasskeyCancelled,
  passkeyErrorMessage,
  passkeysSupported,
} from '@/features/auth/passkey'
import {
  SettingsRow,
  SettingsRowGroup,
  SettingsRowIcon,
  SettingsSection,
} from '@/features/settings/components/SettingsSection'
import { useZodForm } from '@/hooks/useZodForm'
import { useQuery } from '@/lib/connectrpc'
import {
  deletePasskey,
  finishPasskeyRegistration,
  listPasskeys,
  me,
  renamePasskey,
  startPasskeyRegistration,
} from '@/rpc/api/users/v1/users-UsersService_connectquery'
import { Passkey } from '@/rpc/api/users/v1/users_pb'

const nameField = z.string().trim().min(1, 'Name is required.').max(64)

const addSchema = z.object({
  name: nameField,
  password: z.string().min(1, 'Password is required.'),
})

const renameSchema = z.object({ name: nameField })

type Action =
  { kind: 'add' } | { kind: 'rename'; passkey: Passkey } | { kind: 'remove'; passkey: Passkey }

export const PasskeySettings = () => {
  const queryClient = useQueryClient()
  const passkeysQuery = useQuery(listPasskeys)
  const ssoRequired = useQuery(me).data?.ssoRequired ?? false
  const passkeys = passkeysQuery.data?.passkeys ?? []
  const [action, setAction] = useState<Action | null>(null)
  const [adding, setAdding] = useState(false)

  const [recoveryCodes, setRecoveryCodes] = useState<string[]>([])

  // Passkeys count as a second factor, so `me` changes with them.
  const refresh = () =>
    Promise.all([
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({ schema: listPasskeys, cardinality: 'finite' }),
      }),
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({ schema: me, cardinality: 'finite' }),
      }),
    ])

  const closeRecoveryCodes = () => {
    setRecoveryCodes([])
    void refresh()
  }

  const addMethods = useZodForm({
    schema: addSchema,
    defaultValues: { name: '', password: '' },
    mode: 'onSubmit',
  })
  const renameMethods = useZodForm({
    schema: renameSchema,
    defaultValues: { name: '' },
    mode: 'onSubmit',
  })

  const startMut = useMutation(startPasskeyRegistration)
  const finishMut = useMutation(finishPasskeyRegistration)
  const renameMut = useMutation(renamePasskey, {
    onSuccess: () => {
      setAction(null)
      void refresh()
    },
  })
  const deleteMut = useMutation(deletePasskey, {
    onSuccess: () => {
      setAction(null)
      void refresh()
      toast.success('Passkey removed.')
    },
  })

  const closeModal = () => {
    addMethods.reset()
    renameMethods.reset()
    setAction(null)
  }

  const submitAdd = addMethods.handleSubmit(async data => {
    setAdding(true)
    try {
      const { challengeId, optionsJson } = await startMut.mutateAsync({ password: data.password })
      const credentialJson = await createPasskey(optionsJson)
      const res = await finishMut.mutateAsync({ challengeId, credentialJson, name: data.name })
      closeModal()
      toast.success('Passkey added. You can now use it to sign in.')
      if (res.recoveryCodes.length > 0) {
        setRecoveryCodes(res.recoveryCodes)
      } else {
        void refresh()
      }
    } catch (err) {
      if (!isPasskeyCancelled(err)) {
        toast.error(passkeyErrorMessage(err, 'Could not add the passkey.'))
      }
    } finally {
      setAdding(false)
    }
  })

  const submitRename = renameMethods.handleSubmit(data => {
    if (action?.kind !== 'rename') return
    return renameMut
      .mutateAsync({ id: action.passkey.id, name: data.name })
      .catch(err => toast.error(err?.rawMessage ?? 'Could not rename the passkey.'))
  })

  const supported = passkeysSupported()

  // Passkey sign-in is refused under enforced SSO: only leftovers from before are shown, to remove.
  if (ssoRequired && passkeys.length === 0) return null

  return (
    <SettingsSection
      title="Passkeys"
      description={
        ssoRequired
          ? "Your organization signs you in through SSO, so passkeys can't sign you in or be added. Existing ones still verify you after SSO; you can remove them."
          : "Sign in with your fingerprint, face or device PIN instead of a password. Passkeys can't be phished, and stand in for two-factor authentication."
      }
      className="max-w-3xl"
      action={
        !ssoRequired && (
          <Button
            variant="secondary"
            size="sm"
            disabled={!supported}
            onClick={() => {
              addMethods.reset({ name: defaultPasskeyName(), password: '' })
              setAction({ kind: 'add' })
            }}
          >
            Add a passkey
          </Button>
        )
      }
    >
      {!supported && (
        <p className="mb-3 text-[13px] text-muted-foreground">
          This browser doesn&apos;t support passkeys.
        </p>
      )}
      {passkeys.length > 0 && (
        <SettingsRowGroup>
          {passkeys.map(passkey => (
            <SettingsRow
              key={passkey.id}
              title={
                <span className="flex items-center gap-2">
                  <SettingsRowIcon>
                    <KeyRoundIcon />
                  </SettingsRowIcon>
                  {passkey.name}
                </span>
              }
              description={describe(passkey)}
            >
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button variant="ghost" size="sm" aria-label={`Actions for ${passkey.name}`}>
                    <MoreHorizontalIcon size={16} />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end">
                  <DropdownMenuItem
                    onClick={() => {
                      renameMethods.reset({ name: passkey.name })
                      setAction({ kind: 'rename', passkey })
                    }}
                  >
                    Rename
                  </DropdownMenuItem>
                  <DropdownMenuItem
                    className="text-destructive focus:text-destructive"
                    onClick={() => setAction({ kind: 'remove', passkey })}
                  >
                    Remove
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            </SettingsRow>
          ))}
        </SettingsRowGroup>
      )}

      <Modal
        visible={action?.kind === 'add'}
        size="small"
        header="Add a passkey"
        confirmText="Continue"
        loading={adding}
        onCancel={closeModal}
        onConfirm={() => void submitAdd()}
      >
        <Form {...addMethods}>
          <form className="space-y-3 px-5 py-4" onSubmit={submitAdd}>
            <p className="text-sm text-muted-foreground">
              Confirm your password, then follow your browser&apos;s prompt to create the passkey.
            </p>
            <InputFormField
              name="name"
              label="Name"
              control={addMethods.control}
              placeholder="Work laptop"
            />
            <InputFormField
              name="password"
              label="Password"
              control={addMethods.control}
              type="password"
              autoComplete="current-password"
              placeholder="••••••••"
            />
          </form>
        </Form>
      </Modal>

      <Modal
        visible={action?.kind === 'rename'}
        size="small"
        header="Rename passkey"
        confirmText="Save"
        loading={renameMut.isPending}
        onCancel={closeModal}
        onConfirm={() => void submitRename()}
      >
        <Form {...renameMethods}>
          <form className="space-y-3 px-5 py-4" onSubmit={submitRename}>
            <InputFormField name="name" label="Name" control={renameMethods.control} />
          </form>
        </Form>
      </Modal>

      <Modal
        visible={action?.kind === 'remove'}
        size="small"
        header="Remove passkey"
        confirmText="Remove"
        loading={deleteMut.isPending}
        onCancel={closeModal}
        onConfirm={() => {
          if (action?.kind !== 'remove') return
          deleteMut
            .mutateAsync({ id: action.passkey.id })
            .catch(err => toast.error(err?.rawMessage ?? 'Could not remove the passkey.'))
        }}
      >
        <p className="px-5 py-4 text-sm text-muted-foreground">
          {action?.kind === 'remove' && (
            <>
              <span className="font-medium text-foreground">{action.passkey.name}</span> will no
              longer sign you in. Also delete it from your device or password manager.
            </>
          )}
        </p>
      </Modal>
      <Modal
        visible={recoveryCodes.length > 0}
        size="small"
        header="Save your recovery codes"
        confirmText="I've saved them"
        onCancel={closeRecoveryCodes}
        onConfirm={closeRecoveryCodes}
      >
        <div className="space-y-3 px-5 py-4">
          <p className="text-sm text-muted-foreground">
            Your passkey is now your second factor. Each code signs you in once if you lose your
            passkeys. Store them somewhere safe: we can&apos;t show them again.
          </p>
          <pre className="rounded-lg border border-border bg-muted px-4 py-3 font-mono text-sm leading-7">
            {recoveryCodes.join('\n')}
          </pre>
        </div>
      </Modal>
    </SettingsSection>
  )
}

const describe = (passkey: Passkey) => {
  const added = `Added ${format(new Date(passkey.createdAt), 'MMM d, yyyy')}`
  return passkey.lastUsedAt
    ? `${added} · Last used ${formatDistanceToNow(new Date(passkey.lastUsedAt), { addSuffix: true })}`
    : `${added} · Never used`
}
