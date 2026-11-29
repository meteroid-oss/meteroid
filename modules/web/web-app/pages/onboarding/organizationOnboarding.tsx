import { Button } from '@md/ui'
import { Navigate, useNavigate } from 'react-router'

import { OnboardingStep } from '@/features/onboarding/OnboardingStep'
import { OrganizationOnboardingForm } from '@/features/onboarding/organizationOnboardingForm'
import { useQuery } from '@/lib/connectrpc'
import { getInstance } from '@/rpc/api/instance/v1/instance-InstanceService_connectquery'
import { me } from '@/rpc/api/users/v1/users-UsersService_connectquery'

export const OrganizationOnboarding = () => {
  const getInstanceQuery = useQuery(getInstance)
  const meQuery = useQuery(me)

  const navigate = useNavigate()

  if (
    getInstanceQuery?.data?.instanceInitiated &&
    !getInstanceQuery.data.multiOrganizationEnabled &&
    meQuery.data
  ) {
    if (meQuery?.data?.organizations.length >= 1) {
      return (
        <OnboardingStep
          title="You can't create another organization"
          description="This instance allows one organization. Please contact your account manager."
          actions={<Button onClick={() => navigate('/')}>Back</Button>}
        />
      )
    }

    return (
      <OnboardingStep
        title="You don't have access yet"
        description="You don't have access to this instance. Ask your admin for an invite link."
        actions={<Button onClick={() => navigate('/logout')}>Logout</Button>}
      />
    )
  }

  // Someone with an organization already creates the next one on its own page, not as an
  // onboarding step (old links and bookmarks land there).
  if (meQuery.data && meQuery.data.organizations.length >= 1) {
    return <Navigate to="/organizations/new" replace />
  }

  // The layout frames the step.
  return <OrganizationOnboardingForm />
}
