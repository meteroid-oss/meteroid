import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  Form,
  Hint,
  InputFormField,
  Spinner,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { format, formatDistanceToNow } from 'date-fns'
import { KeyRoundIcon, MoreVerticalIcon } from 'lucide-react'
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
import { ROW_MENU } from '@/features/pricing/lines/editorStyles'
import { RecoveryCodes } from '@/features/profile/RecoveryCodes'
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

const removeSchema = z.object({ password: z.string().min(1, 'Password is required.') })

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

  const removeMethods = useZodForm({
    schema: removeSchema,
    defaultValues: { password: '' },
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
      removeMethods.reset()
      setAction(null)
      void refresh()
      toast.success('Passkey removed.')
    },
  })

  const closeModal = () => {
    addMethods.reset()
    renameMethods.reset()
    removeMethods.reset()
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

  const submitRemove = removeMethods.handleSubmit(data => {
    if (action?.kind !== 'remove') return
    return deleteMut
      .mutateAsync({ id: action.passkey.id, password: data.password })
      .catch(err => toast.error(err?.rawMessage ?? 'Could not remove the passkey.'))
  })

  const supported = passkeysSupported()

  // Passkey sign-in is refused under enforced SSO: only leftovers from before are shown, to remove.
  if (ssoRequired && passkeys.length === 0) return null

  return (
    <SettingsSection
      title={
        <span className="flex items-center gap-1.5">
          Passkeys
          {!ssoRequired && (
            <Hint>
              Sign in with your fingerprint, face or device PIN instead of a password. Passkeys
              can&apos;t be phished, and stand in for two-factor authentication.
            </Hint>
          )}
        </span>
      }
      description={
        ssoRequired &&
        "Your organization signs you in through SSO, so passkeys can't sign you in or be added. Existing ones still verify you after SSO; you can remove them."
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
                  <button
                    type="button"
                    className={ROW_MENU}
                    aria-label={`Actions for ${passkey.name}`}
                  >
                    <MoreVerticalIcon size={14} />
                  </button>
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

      <Dialog open={action?.kind === 'add'} onOpenChange={open => !open && closeModal()}>
        <DialogContent size="md">
          <Form {...addMethods}>
            <form className="grid gap-4" onSubmit={submitAdd}>
              <DialogHeader>
                <DialogTitle>Add a passkey</DialogTitle>
                <DialogDescription>
                  Confirm your password, then follow your browser&apos;s prompt.
                </DialogDescription>
              </DialogHeader>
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
              <DialogFooter>
                <Button type="button" variant="outline" onClick={closeModal} disabled={adding}>
                  Cancel
                </Button>
                <Button type="submit" disabled={adding} hasIcon={adding}>
                  {adding && <Spinner />}
                  Continue
                </Button>
              </DialogFooter>
            </form>
          </Form>
        </DialogContent>
      </Dialog>

      <Dialog open={action?.kind === 'rename'} onOpenChange={open => !open && closeModal()}>
        <DialogContent size="sm">
          <Form {...renameMethods}>
            <form className="grid gap-4" onSubmit={submitRename}>
              <DialogHeader>
                <DialogTitle>Rename passkey</DialogTitle>
                <DialogDescription className="sr-only">The passkey&apos;s name.</DialogDescription>
              </DialogHeader>
              <InputFormField name="name" label="Name" control={renameMethods.control} />
              <DialogFooter>
                <Button
                  type="button"
                  variant="outline"
                  onClick={closeModal}
                  disabled={renameMut.isPending}
                >
                  Cancel
                </Button>
                <Button
                  type="submit"
                  disabled={renameMut.isPending}
                  hasIcon={renameMut.isPending}
                >
                  {renameMut.isPending && <Spinner />}
                  Rename passkey
                </Button>
              </DialogFooter>
            </form>
          </Form>
        </DialogContent>
      </Dialog>

      <Dialog open={action?.kind === 'remove'} onOpenChange={open => !open && closeModal()}>
        <DialogContent size="sm">
          <Form {...removeMethods}>
            <form className="grid gap-4" onSubmit={submitRemove}>
              <DialogHeader>
                <DialogTitle>Remove passkey</DialogTitle>
                <DialogDescription>
                  {action?.kind === 'remove' && (
                    <>
                      <span className="font-medium text-foreground">{action.passkey.name}</span>{' '}
                      will no longer sign you in. Also delete it from your device or password
                      manager.
                    </>
                  )}
                </DialogDescription>
              </DialogHeader>
              <InputFormField
                name="password"
                label="Password"
                control={removeMethods.control}
                type="password"
                autoComplete="current-password"
                placeholder="••••••••"
              />
              <DialogFooter>
                <Button
                  type="button"
                  variant="outline"
                  onClick={closeModal}
                  disabled={deleteMut.isPending}
                >
                  Cancel
                </Button>
                <Button
                  type="submit"
                  variant="destructive"
                  disabled={deleteMut.isPending}
                  hasIcon={deleteMut.isPending}
                >
                  {deleteMut.isPending && <Spinner />}
                  Remove passkey
                </Button>
              </DialogFooter>
            </form>
          </Form>
        </DialogContent>
      </Dialog>

      <Dialog open={recoveryCodes.length > 0} onOpenChange={open => !open && closeRecoveryCodes()}>
        <DialogContent size="sm">
          <DialogHeader>
            <DialogTitle>Save your recovery codes</DialogTitle>
            <DialogDescription>
              Each code signs you in once if you lose your passkeys. Store them somewhere safe: we
              can&apos;t show them again.
            </DialogDescription>
          </DialogHeader>
          <RecoveryCodes codes={recoveryCodes} />
          <DialogFooter>
            <Button type="button" onClick={closeRecoveryCodes}>
              I&apos;ve saved them
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </SettingsSection>
  )
}

const describe = (passkey: Passkey) => {
  const added = `Added ${format(new Date(passkey.createdAt), 'MMM d, yyyy')}`
  return passkey.lastUsedAt
    ? `${added} · Last used ${formatDistanceToNow(new Date(passkey.lastUsedAt), { addSuffix: true })}`
    : `${added} · Never used`
}
