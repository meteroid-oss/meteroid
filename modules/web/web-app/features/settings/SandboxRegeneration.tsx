import { ConnectError } from '@connectrpc/connect'
import { skipToken, useMutation } from '@connectrpc/connect-query'
import { Modal } from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { useNavigate } from 'react-router'
import { toast } from 'sonner'

import { TENANT_RESTORE_WINDOW_LABEL } from '@/features/settings/PendingDeletionTenants'
import { useOrganizationSlug } from '@/hooks/useOrganization'
import { useQuery } from '@/lib/connectrpc'
import { getCurrentOrganizations } from '@/rpc/api/organizations/v1/organizations-OrganizationsService_connectquery'
import { TenantEnvironmentEnum } from '@/rpc/api/tenants/v1/models_pb'
import {
  activeTenant,
  getSandboxUpgrade,
  regenerateSandbox,
} from '@/rpc/api/tenants/v1/tenants-TenantsService_connectquery'
import { OrganizationUserRole } from '@/rpc/api/users/v1/models_pb'

const dismissedKey = (tenantId: string) => `sandbox-upgrade-dismissed:${tenantId}`

const readDismissed = (tenantId: string) => {
  try {
    return window.localStorage.getItem(dismissedKey(tenantId)) === '1'
  } catch {
    return false
  }
}

/** Whether the active sandbox can be replaced by one of the current edition, and the action. */
export const useSandboxRegeneration = () => {
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const organizationSlug = useOrganizationSlug()
  const tenant = useQuery(activeTenant).data?.tenant
  const isAdmin = useQuery(getCurrentOrganizations).data?.role === OrganizationUserRole.ADMIN
  const eligible = isAdmin && tenant?.environment === TenantEnvironmentEnum.SANDBOX

  const available =
    useQuery(getSandboxUpgrade, eligible && tenant ? { tenantId: tenant.id } : skipToken).data
      ?.available ?? false

  const mutation = useMutation(regenerateSandbox, {
    onSuccess: async ({ tenant: created }) => {
      await queryClient.invalidateQueries()
      toast.success('Your new sandbox is ready', {
        description: `The previous one is scheduled for deletion. You can restore it within ${TENANT_RESTORE_WINDOW_LABEL} from Settings › General.`,
      })
      if (created) navigate(`/${organizationSlug}/${created.slug}`)
    },
    onError: (err: Error) =>
      toast.error(ConnectError.from(err).rawMessage || 'Failed to regenerate the sandbox'),
  })

  return {
    tenant,
    available,
    pending: mutation.isPending,
    regenerate: () => tenant && mutation.mutate({ tenantId: tenant.id }),
  }
}

export const RegenerationWarning = ({ name }: { name: string }) => (
  <div className="space-y-2">
    <p>A new sandbox, filled with the latest example data, replaces &quot;{name}&quot;.</p>
    <ul className="list-disc space-y-1 pl-5">
      <li>
        &quot;{name}&quot; is deleted with everything in it: customers, plans, invoices, API keys,
        webhooks and connected integrations. Reconnect what you need in the new one.
      </li>
      <li>It can be restored within {TENANT_RESTORE_WINDOW_LABEL}, then it is gone for good.</li>
      <li>You can do this once per sandbox edition.</li>
    </ul>
  </div>
)

/** Offers a sandbox of an older edition a fresh one, once; also in Settings › General. */
export const SandboxUpgradePrompt = () => {
  const { tenant, available, pending, regenerate } = useSandboxRegeneration()
  const [dismissedNow, setDismissedNow] = useState<string | null>(null)

  if (!tenant || !available || dismissedNow === tenant.id || readDismissed(tenant.id)) {
    return null
  }

  const dismiss = () => {
    try {
      window.localStorage.setItem(dismissedKey(tenant.id), '1')
    } catch {
      // Dismissed for this session only.
    }
    setDismissedNow(tenant.id)
  }

  return (
    <Modal
      visible
      header="A new sandbox edition is available"
      onCancel={dismiss}
      cancelText="Not now"
      onConfirm={regenerate}
      confirmText="Regenerate my sandbox"
      loading={pending}
      layout="vertical"
    >
      <div className="space-y-3 px-5 py-4 text-sm">
        <RegenerationWarning name={tenant.name} />
        <p className="text-muted-foreground">You can also do it later from Settings › General.</p>
      </div>
    </Modal>
  )
}
