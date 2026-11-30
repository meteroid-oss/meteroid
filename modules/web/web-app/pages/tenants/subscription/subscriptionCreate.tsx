import { useSetAtom } from 'jotai'
import { useResetAtom } from 'jotai/utils'
import { useEffect } from 'react'
import { Wizard } from 'react-use-wizard'

import { TenantPageLayout } from '@/components/layouts'
import { DetailPageFrame } from '@/components/layouts/DetailLayout'
import { ListPageHeader } from '@/components/layouts/ListPageLayout'
import { useBasePath } from '@/hooks/useBasePath'
import { StepPlanAndCustomer } from '@/pages/tenants/subscription/create/StepPlanAndCustomer'
import { StepReviewAndCreate } from '@/pages/tenants/subscription/create/StepReviewAndCreate'
import { StepSettings } from '@/pages/tenants/subscription/create/StepSettings'
import { LeaveGuard, subscriptionStartedAtom } from '@/pages/tenants/subscription/create/leaveGuard'
import { createSubscriptionAtom } from '@/pages/tenants/subscription/create/state'

/**
 * New subscription: the detail pages' frame (the list pages' top bar, the card surface under it),
 * the steps in one centred column of at most 800px, each ending on its actions.
 */
export const SubscriptionCreate = () => {
  const basePath = useBasePath()
  const resetState = useResetAtom(createSubscriptionAtom)
  const setStarted = useSetAtom(subscriptionStartedAtom)

  useEffect(() => {
    return () => {
      resetState()
      setStarted(false)
    }
  }, [])

  return (
    <TenantPageLayout>
      <DetailPageFrame
        header={
          <ListPageHeader
            breadcrumbs={[{ label: 'Subscriptions', to: `${basePath}/subscriptions` }]}
            title="New subscription"
          />
        }
      >
        <div className="px-6 pb-10 pt-12 lg:px-10">
          <div className="mx-auto flex w-full max-w-[800px] flex-col">
            <LeaveGuard />
            <Wizard onStepChange={() => window.scrollTo({ top: 0 })}>
              <StepPlanAndCustomer />
              <StepSettings />
              <StepReviewAndCreate />
            </Wizard>
          </div>
        </div>
      </DetailPageFrame>
    </TenantPageLayout>
  )
}
