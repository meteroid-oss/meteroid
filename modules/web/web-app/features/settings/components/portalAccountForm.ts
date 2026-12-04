import { z } from 'zod'

import { PortalAccess } from '@/rpc/api/selfserve/v1/policy_pb'

import type { AccountKey } from '@/features/settings/components/PortalAccessSelect'
import type { AccountActions, PortalAccountSchema } from '@/rpc/api/selfserve/v1/policy_pb'
import type { MessageInitShape } from '@bufbuild/protobuf'

const access = z.enum(PortalAccess)

export const portalAccountSchema = z.object({
  managePaymentMethods: access,
  editBillingDetails: access,
  topUp: access,
  autoTopUp: access,
  spendLimits: access,
  spendLimitStops: z.boolean(),
})

export type PortalAccountValues = z.infer<typeof portalAccountSchema>

type StoredPortalAccount = {
  actions?: Partial<Pick<AccountActions, AccountKey>>
  spendLimitStops: boolean
}

// The server answers every action specified; these only stand in for one it left out.
const DEFAULTS: Record<AccountKey, PortalAccess> = {
  managePaymentMethods: PortalAccess.ALLOWED,
  editBillingDetails: PortalAccess.ALLOWED,
  topUp: PortalAccess.HIDDEN,
  autoTopUp: PortalAccess.HIDDEN,
  spendLimits: PortalAccess.HIDDEN,
}

const specified = (account: StoredPortalAccount, key: AccountKey) => {
  const value = account.actions?.[key]
  return value === undefined || value === PortalAccess.UNSPECIFIED ? DEFAULTS[key] : value
}

export const portalAccountValues = (
  account: StoredPortalAccount | undefined
): PortalAccountValues | undefined =>
  account
    ? {
        managePaymentMethods: specified(account, 'managePaymentMethods'),
        editBillingDetails: specified(account, 'editBillingDetails'),
        topUp: specified(account, 'topUp'),
        autoTopUp: specified(account, 'autoTopUp'),
        spendLimits: specified(account, 'spendLimits'),
        spendLimitStops: account.spendLimitStops,
      }
    : undefined

export const portalAccountUpdate = (
  values: PortalAccountValues
): MessageInitShape<typeof PortalAccountSchema> => ({
  actions: {
    managePaymentMethods: values.managePaymentMethods,
    editBillingDetails: values.editBillingDetails,
    topUp: values.topUp,
    autoTopUp: values.autoTopUp,
    spendLimits: values.spendLimits,
  },
  spendLimitStops: values.spendLimitStops,
})
