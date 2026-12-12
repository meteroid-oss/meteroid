import { Button } from '@md/ui'
import { XIcon } from 'lucide-react'
import { useCallback, useEffect } from 'react'
import { useNavigate } from 'react-router'

import { AsciiArt } from '@/components/empty-state/AsciiArt'
import { MeteroidTitle } from '@/components/svg'
import { OnboardingStep } from '@/features/onboarding/OnboardingStep'
import { OrganizationOnboardingForm } from '@/features/onboarding/organizationOnboardingForm'
import { useQuery } from '@/lib/connectrpc'
import { getInstance } from '@/rpc/api/instance/v1/instance-InstanceService_connectquery'
import { me } from '@/rpc/api/users/v1/users-UsersService_connectquery'

/**
 * "New organization" from the app: a page of its own rather than the onboarding's workspace step,
 * which would offer a Back to a profile already made. One centred column in the app's theme, the
 * meteoroid above the form; Cancel, the close button or Escape return to where you were.
 */
export const NewOrganization = () => {
  const navigate = useNavigate()
  const instance = useQuery(getInstance).data
  const meData = useQuery(me).data

  // Back to the page it was opened from; straight to the app when opened directly.
  const leave = useCallback(() => {
    if ((window.history.state?.idx ?? 0) > 0) navigate(-1)
    else navigate('/')
  }, [navigate])

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      // A select or popover closing on Escape handles it first.
      if (event.key === 'Escape' && !event.defaultPrevented) leave()
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [leave])

  // As the onboarding's step: an instance with one organization only allows no other.
  const blocked =
    !!instance?.instanceInitiated &&
    !instance.multiOrganizationEnabled &&
    (meData?.organizations.length ?? 0) >= 1

  return (
    <div className="flex min-h-screen flex-col bg-background">
      <header className="flex items-center justify-between px-6 py-5">
        <MeteroidTitle />
        <Button
          variant="ghost"
          size="icon"
          className="size-8 text-muted-foreground"
          onClick={leave}
          aria-label="Close"
        >
          <XIcon className="size-4" />
        </Button>
      </header>

      <main className="flex flex-1 flex-col items-center justify-center px-6 pb-24">
        <div className="flex w-full max-w-[400px] flex-col items-center">
          <AsciiArt scene="workspace" fontSize={6} className="mb-6" />
          {blocked ? (
            <OnboardingStep
              title="You can't create another organization"
              description="This instance allows one organization. Please contact your account manager."
              actions={<Button onClick={leave}>Back</Button>}
            />
          ) : (
            <OrganizationOnboardingForm standalone onCancel={leave} />
          )}
        </div>
      </main>
    </div>
  )
}
