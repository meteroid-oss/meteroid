import { Navigate, useNavigate, useSearchParams } from 'react-router'

import { PROFILE_DRAFT_KEY, UserOnboardingForm } from '@/features/onboarding/userOnboardingForm'
import { useIsCloud } from '@/hooks/useIsCloud'
import { useQuery } from '@/lib/connectrpc'
import { me } from '@/rpc/api/users/v1/users-UsersService_connectquery'

export const UserOnboarding = () => {
  const meQuery = useQuery(me)
  const isCloud = useIsCloud()
  const navigate = useNavigate()
  // Back from the workspace step (`?edit=1`): the saved profile, to change before moving on again.
  const [params] = useSearchParams()
  const revisit = params.get('edit') === '1'

  if (meQuery.data?.user?.onboarded && !revisit) {
    if (meQuery.data?.organizations.length >= 1) {
      // this was an invite & the user is new, so he has a single org
      return <Navigate to={`/${meQuery.data.organizations[0].slug}`} />
    } else {
      return <Navigate to="/onboarding/organization" />
    }
  }

  // The layout frames the step.
  // Mounted once the edition is known: the questions it asks set the form's schema.
  if (revisit) {
    if (!meQuery.data || isCloud === undefined) return null
    const user = meQuery.data.user
    const draft = readDraft()
    return (
      <UserOnboardingForm
        asksAboutUser={isCloud}
        defaultValues={{
          firstName: draft?.firstName ?? user?.firstName ?? '',
          lastName: draft?.lastName ?? user?.lastName ?? '',
          department: draft?.department ?? user?.department,
          heardFrom: draft?.heardFrom,
        }}
        onDone={() => navigate('/onboarding/organization')}
      />
    )
  }

  return isCloud !== undefined ? <UserOnboardingForm asksAboutUser={isCloud} /> : null
}

const readDraft = ():
  Partial<Record<'firstName' | 'lastName' | 'department' | 'heardFrom', string>> | undefined => {
  try {
    return JSON.parse(sessionStorage.getItem(PROFILE_DRAFT_KEY) ?? 'null') ?? undefined
  } catch {
    return undefined
  }
}
