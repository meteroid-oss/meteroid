import { skipToken } from '@connectrpc/connect-query'

import { grants } from '@/features/settings/permissions'
import { useQuery } from '@/lib/connectrpc'
import { useTypedParams } from '@/lib/utils/params'
import { getCurrentOrganizations } from '@/rpc/api/organizations/v1/organizations-OrganizationsService_connectquery'
import { TenantStatusEnum } from '@/rpc/api/tenants/v1/models_pb'
import { activeTenant } from '@/rpc/api/tenants/v1/tenants-TenantsService_connectquery'

/**
 * The calling user's effective permission codes in the current organization.
 *
 * Admins receive the full set from the backend, so `has('roles:manage')` is a
 * governance check that works for both admins and custom governance roles.
 * UX-only: server-side RBAC enforcement remains authoritative.
 */
export const usePermissions = () => {
  const { data, isLoading } = useQuery(getCurrentOrganizations)
  const { tenantSlug } = useTypedParams()
  const tenant = useQuery(activeTenant, tenantSlug ? undefined : skipToken).data?.tenant
  // A tenant pending deletion opens read-only, as the backend serves it.
  const readOnly = tenant?.status === TenantStatusEnum.PENDING_DELETION
  const permissions = data?.permissions ?? []
  return {
    permissions,
    isLoading,
    // Manage is a superset of view, and sending invoices implies reading them. Mirrors the
    // backend `RolePermissions::contains` implication, which stays authoritative.
    has: (code: string) => (!readOnly || code.endsWith(':read')) && grants(permissions, code),
  }
}
