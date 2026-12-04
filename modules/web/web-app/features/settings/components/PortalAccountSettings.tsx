import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import { Form, Skeleton } from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { useEffect, useMemo } from 'react'
import { useController } from 'react-hook-form'
import { toast } from 'sonner'

import { Slot } from '@/edition'
import { PlanLockChip } from '@/features/settings/components/PlanLockChip'
import {
  ACCOUNT_ACTIONS,
  PortalAccessSelect,
} from '@/features/settings/components/PortalAccessSelect'
import {
  SettingsRow,
  SettingsRowGroup,
  SettingsSection,
} from '@/features/settings/components/SettingsSection'
import { UnsavedChangesBar } from '@/features/settings/components/UnsavedChangesBar'
import {
  PortalAccountValues,
  portalAccountSchema,
  portalAccountUpdate,
  portalAccountValues,
} from '@/features/settings/components/portalAccountForm'
import { entitlementCodes, useGate } from '@/hooks/useEntitlement'
import { usePermissions } from '@/hooks/usePermissions'
import { useZodForm } from '@/hooks/useZodForm'
import { useQuery } from '@/lib/connectrpc'
import { rpcErrorMessage } from '@/lib/rpcError'
import {
  getPortalAccount,
  savePortalAccount,
} from '@/rpc/api/selfserve/v1/account-PortalAccountService_connectquery'

import type { AccountKey } from '@/features/settings/components/PortalAccessSelect'
import type { Control } from 'react-hook-form'

/** A grey subhead over the rows of a group, in the settings rows' frame and rules. */
export const SettingsRowSubhead = ({ children }: { children: string }) => (
  <div className="flex h-8 items-center border-t border-border bg-foreground/[0.025] px-4 text-xs text-muted-foreground first:border-t-0">
    {children}
  </div>
)

const AccessRow = ({
  control,
  name,
  disabled,
  locked,
  onlyAllowed,
}: {
  control: Control<PortalAccountValues>
  name: AccountKey
  disabled: boolean
  locked?: boolean
  onlyAllowed?: boolean
}) => {
  const action = ACCOUNT_ACTIONS.find(a => a.key === name)!
  const { field } = useController({ control, name })
  return (
    <SettingsRow
      title={
        <>
          {action.label}
          {locked && <PlanLockChip />}
        </>
      }
    >
      <PortalAccessSelect
        label={action.label}
        value={field.value}
        choices={action.choices}
        onlyAllowed={onlyAllowed}
        disabled={disabled}
        onChange={access => access !== undefined && field.onChange(access)}
      />
    </SettingsRow>
  )
}

/** What every customer may do on their account in the portal: payment, billing details, credit. */
export const PortalAccountSettings = ({ divided = false }: { divided?: boolean }) => {
  const canManage = usePermissions().has('policies:manage')
  const queryClient = useQueryClient()
  // Restricting payment methods or billing details is part of the portal's self-service.
  const gate = useGate(entitlementCodes.PORTAL_SELF_SERVICE)
  const query = useQuery(getPortalAccount)
  const methods = useZodForm({ schema: portalAccountSchema })

  const { reset } = methods
  // Reset on new stored values only: a refetch answering the same values under a new object
  // keeps the operator's edits.
  const stored = useMemo(() => portalAccountValues(query.data?.account), [query.data])
  const storedKey = JSON.stringify(stored)
  useEffect(() => {
    reset(stored)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [storedKey, reset])

  const saveMut = useMutation(savePortalAccount, {
    onSuccess: async res => {
      reset(portalAccountValues(res.account))
      await queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({ schema: getPortalAccount, cardinality: undefined }),
      })
      toast.success('Customer portal saved')
    },
    onError: error => toast.error(rpcErrorMessage(error, 'The customer portal could not be saved')),
  })

  const onSubmit = async (values: PortalAccountValues) => {
    await saveMut.mutateAsync({ account: portalAccountUpdate(values) })
  }

  const disabled = !stored
  const rowProps = { control: methods.control, disabled }

  return (
    <Form {...methods}>
      <form onSubmit={methods.handleSubmit(onSubmit)}>
        <SettingsSection readOnly={!canManage} divided={divided} title="Account">
          {query.isLoading ? (
            <Skeleton className="h-64 w-full rounded-lg" />
          ) : query.error ? (
            <p role="alert" className="text-[13px] text-destructive">
              {rpcErrorMessage(query.error, 'The account settings could not be loaded')}
            </p>
          ) : (
            <SettingsRowGroup>
              <SettingsRowSubhead>Payment & billing</SettingsRowSubhead>
              {(['managePaymentMethods', 'editBillingDetails'] as const).map(name => (
                <AccessRow
                  key={name}
                  {...rowProps}
                  name={name}
                  locked={gate === 'locked'}
                  onlyAllowed={gate !== 'open'}
                />
              ))}
              <SettingsRowSubhead>Credit</SettingsRowSubhead>
              <AccessRow {...rowProps} name="topUp" />
              <Slot name="portalAccountSettings.rows" control={methods.control} disabled={disabled} />
            </SettingsRowGroup>
          )}
        </SettingsSection>
        <UnsavedChangesBar
          show={methods.formState.isDirty}
          saving={saveMut.isPending}
          onDiscard={() => methods.reset()}
        />
      </form>
    </Form>
  )
}
