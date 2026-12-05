import { useOrganizationSlug } from '@/hooks/useOrganization'
import { useTenant } from '@/hooks/useTenant'
import { useQuery } from '@/lib/connectrpc'
import { TenantEnvironmentEnum, TenantStatusEnum } from '@/rpc/api/tenants/v1/models_pb'
import { listTenants } from '@/rpc/api/tenants/v1/tenants-TenantsService_connectquery'

export const isSandboxEnvironment = (environment: TenantEnvironmentEnum | undefined) =>
  environment === TenantEnvironmentEnum.SANDBOX || environment === TenantEnvironmentEnum.DEMO

/**
 * The absolute path of `path` (tenant-relative) in the organization's oldest active sandbox (the
 * one made at signup; tenants are listed oldest first); `undefined` while loading, without one, or
 * from a sandbox or demo tenant.
 */
export const useSandboxPath = (path?: string): string | undefined => {
  const organizationSlug = useOrganizationSlug()
  const { tenant } = useTenant()
  const tenants = useQuery(listTenants).data?.tenants
  if (!tenant || !tenants || isSandboxEnvironment(tenant.environment)) return undefined
  const sandbox = tenants.find(
    t => t.environment === TenantEnvironmentEnum.SANDBOX && t.status === TenantStatusEnum.ACTIVE
  )
  return sandbox ? `/${organizationSlug}/${sandbox.slug}/${path ?? ''}` : undefined
}

/** A product's page, relative to the tenant. */
export const productPath = (productCode: string) => `products/${productCode}`
