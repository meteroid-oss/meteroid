import { useMutation } from '@connectrpc/connect-query'
import { toast } from 'sonner'

import { slotItems } from '@/edition'
import { cancelSubscription } from '@/rpc/portal/subscription/v1/subscription-PortalSubscriptionService_connectquery'

import { date } from '../format'
import { useInvalidatePortal } from '../hooks'
import { Modal, ModalCloseButton, PButton } from '../primitives'
import { customerError } from '../walletFormat'

import type { CancelFlowOutcome } from '@/edition/types'

interface CancelSubscriptionProps {
  open: boolean
  onClose: () => void
  onDone: (outcome: CancelFlowOutcome, effectiveDate?: string) => void
  subscriptionId: string
  planName: string
  periodEnd?: string
  /** Set when the contract locks the period's end: the cancellation takes this term end. */
  contractEndsOn?: string
  /** The free plan the customer moves to once the subscription ends. */
  returnsTo?: string
}

/** ", then you move to Free" when the cancellation returns the customer to a free plan. */
export const thenMovesTo = (returnsTo?: string) =>
  returnsTo ? `, then you move to ${returnsTo}` : ''

/** The module's cancel flow when one is installed, else the plain confirmation. */
export const CancelSubscription = (props: CancelSubscriptionProps) => {
  const [Flow] = slotItems('portal.subscription.cancelFlow')
  if (props.contractEndsOn) return <ContractCancel {...props} endsOn={props.contractEndsOn} />
  const fallback = <PlainCancel {...props} />
  return Flow ? <Flow {...props} fallback={fallback} /> : fallback
}

const PlainCancel = ({
  open,
  onClose,
  onDone,
  subscriptionId,
  planName,
  periodEnd,
  returnsTo,
}: CancelSubscriptionProps) => {
  const cancel = useMutation(cancelSubscription)
  const invalidatePortal = useInvalidatePortal()
  const confirm = async () => {
    try {
      await cancel.mutateAsync({ subscriptionId })
      await invalidatePortal()
      toast.success(
        periodEnd
          ? `Your subscription ends on ${date(periodEnd)}${thenMovesTo(returnsTo)}.`
          : 'Cancellation scheduled'
      )
      onDone('cancelled', periodEnd)
    } catch (e) {
      toast.error(customerError(e, 'Unable to cancel'))
    }
  }
  return (
    <Modal open={open} onClose={onClose} maxWidth={420}>
      <div style={{ padding: 24, display: 'flex', flexDirection: 'column', gap: 14 }}>
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
          <span style={{ fontSize: 16, fontWeight: 600 }}>
            Cancel your {planName} subscription?
          </span>
          <ModalCloseButton onClose={onClose} />
        </div>
        <p style={{ fontSize: 13, color: 'var(--mtp-text-2)', lineHeight: 1.5, margin: 0 }}>
          {periodEnd
            ? `Your subscription stays active until ${date(periodEnd)}${thenMovesTo(returnsTo)}. You can undo this until then.`
            : `Your subscription stays active until the end of the period${thenMovesTo(returnsTo)}. You can undo this until then.`}
        </p>
        <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 9, marginTop: 4 }}>
          <PButton variant="secondary" onClick={onClose}>
            Keep subscription
          </PButton>
          <PButton variant="danger" onClick={confirm} loading={cancel.isPending}>
            Cancel subscription
          </PButton>
        </div>
      </div>
    </Modal>
  )
}

/** A contract running past the period: the cancellation is taken for its term end. */
const ContractCancel = ({
  open,
  onClose,
  onDone,
  subscriptionId,
  planName,
  endsOn,
  returnsTo,
}: CancelSubscriptionProps & { endsOn: string }) => {
  const cancel = useMutation(cancelSubscription)
  const invalidatePortal = useInvalidatePortal()
  const confirm = async () => {
    try {
      const res = await cancel.mutateAsync({ subscriptionId, atContractEnd: true })
      await invalidatePortal()
      toast.success(
        `Your subscription ends on ${date(res.effectiveDate)}${thenMovesTo(returnsTo)}.`
      )
      onDone('cancelled', res.effectiveDate)
    } catch (e) {
      toast.error(customerError(e, 'Unable to cancel'))
    }
  }
  return (
    <Modal open={open} onClose={onClose} maxWidth={420}>
      <div style={{ padding: 24, display: 'flex', flexDirection: 'column', gap: 14 }}>
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
          <span style={{ fontSize: 16, fontWeight: 600 }}>
            Cancel your {planName} subscription?
          </span>
          <ModalCloseButton onClose={onClose} />
        </div>
        <p style={{ fontSize: 13, color: 'var(--mtp-text-2)', lineHeight: 1.5, margin: 0 }}>
          Your contract runs until {date(endsOn)}. You can cancel now for that date: the
          subscription stays active until then{thenMovesTo(returnsTo)}, and you can undo this until
          then. To end it earlier, contact your account manager.
        </p>
        <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 9, marginTop: 4 }}>
          <PButton variant="secondary" onClick={onClose}>
            Keep subscription
          </PButton>
          <PButton variant="danger" onClick={confirm} loading={cancel.isPending}>
            Cancel on {date(endsOn)}
          </PButton>
        </div>
      </div>
    </Modal>
  )
}
