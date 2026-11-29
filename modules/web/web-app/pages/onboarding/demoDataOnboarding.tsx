import { Navigate, useParams } from 'react-router'

import { DemoDataOnboardingForm } from '@/features/onboarding/demoDataOnboardingForm'
import { useQuery } from '@/lib/connectrpc'
import { TenantEnvironmentEnum } from '@/rpc/api/tenants/v1/models_pb'
import { listTenants } from '@/rpc/api/tenants/v1/tenants-TenantsService_connectquery'

export const DemoDataOnboarding = () => {
  const { organizationSlug } = useParams()
  const tenantsQuery = useQuery(listTenants)

  if (!organizationSlug) {
    return <Navigate to="/" />
  }
  // Offered once: an organization that already has a sandbox goes straight in.
  if (tenantsQuery.data?.tenants.some(t => t.environment === TenantEnvironmentEnum.SANDBOX)) {
    return <Navigate to={`/${organizationSlug}`} />
  }

  // The layout frames the step.
  return tenantsQuery.isLoading ? null : (
    <DemoDataOnboardingForm organizationSlug={organizationSlug} />
  )
}
