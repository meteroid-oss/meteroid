import { Modal } from '@md/ui'
import { atom, useAtomValue } from 'jotai'
import { useEffect } from 'react'
import { useBlocker } from 'react-router'

import ConfirmationModal from '@/components/ConfirmationModal'

/** The new subscription has been started: a customer or a plan picked. UI only: asks before leaving. */
export const subscriptionStartedAtom = atom(false)

// Leaving on purpose (to the subscription just created) goes through without asking. A plain
// variable, not state: it is read in the same tick as the navigation it lets through.
let leavingOnPurpose = false
export const leaveOnPurpose = () => {
  leavingOnPurpose = true
}

/**
 * Asks before leaving a started subscription: within the app (a link, Cancel, the sidebar) with a
 * dialog, and on closing or reloading the tab with the browser's own prompt.
 */
export const LeaveGuard = () => {
  const started = useAtomValue(subscriptionStartedAtom)

  useEffect(() => {
    leavingOnPurpose = false
  }, [])

  const blocker = useBlocker(
    ({ currentLocation, nextLocation }) =>
      started && !leavingOnPurpose && currentLocation.pathname !== nextLocation.pathname
  )

  useEffect(() => {
    if (!started) return
    const onBeforeUnload = (e: BeforeUnloadEvent) => {
      e.preventDefault()
    }
    window.addEventListener('beforeunload', onBeforeUnload)
    return () => window.removeEventListener('beforeunload', onBeforeUnload)
  }, [started])

  // The app's discard confirmation; its text in the modal's content, as the other panels put it.
  return (
    <ConfirmationModal
      visible={blocker.state === 'blocked'}
      danger
      header="Discard unsaved changes?"
      buttonLabel="Discard"
      onSelectCancel={() => blocker.state === 'blocked' && blocker.reset()}
      onSelectConfirm={() => blocker.state === 'blocked' && blocker.proceed()}
    >
      <Modal.Content>
        <p className="py-4 text-sm text-muted-foreground">
          The subscription hasn&apos;t been created yet. If you leave now, what you&apos;ve filled
          in is lost.
        </p>
      </Modal.Content>
    </ConfirmationModal>
  )
}
