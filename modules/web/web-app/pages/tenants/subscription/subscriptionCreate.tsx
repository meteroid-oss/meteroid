import { useSetAtom } from 'jotai'
import { useResetAtom } from 'jotai/utils'
import { useEffect } from 'react'
import { Wizard } from 'react-use-wizard'

import { StepPlanAndCustomer } from '@/pages/tenants/subscription/create/StepPlanAndCustomer'
import { StepReviewAndCreate } from '@/pages/tenants/subscription/create/StepReviewAndCreate'
import {
  SUBSCRIPTION_EDITOR_ID,
  SubscriptionEditorBody,
  SubscriptionEditorHeader,
  SubscriptionEditorShell,
} from '@/pages/tenants/subscription/create/SubscriptionEditor'
import { LeaveGuard, subscriptionStartedAtom } from '@/pages/tenants/subscription/create/leaveGuard'
import { createSubscriptionAtom, phaseFiguresAtom } from '@/pages/tenants/subscription/create/state'

/**
 * New subscription, built as a quote is: over the whole window, one page to set it up and a review
 * to create it from, each in one centred column with the summary beside it.
 */
export const SubscriptionCreate = () => {
  const resetState = useResetAtom(createSubscriptionAtom)
  const setStarted = useSetAtom(subscriptionStartedAtom)
  const setFigures = useSetAtom(phaseFiguresAtom)
  const setState = useSetAtom(createSubscriptionAtom)

  useEffect(() => {
    // The form's default was built when the app loaded, maybe on another day.
    setState(prev => (prev.startsToday ? { ...prev, startDate: new Date() } : prev))
    return () => {
      resetState()
      setStarted(false)
      setFigures(undefined)
    }
  }, [])

  return (
    <SubscriptionEditorShell>
      <LeaveGuard />
      <Wizard
        header={<SubscriptionEditorHeader />}
        wrapper={<SubscriptionEditorBody />}
        onStepChange={() => document.getElementById(SUBSCRIPTION_EDITOR_ID)?.scrollTo({ top: 0 })}
      >
        <StepPlanAndCustomer />
        <StepReviewAndCreate />
      </Wizard>
    </SubscriptionEditorShell>
  )
}
