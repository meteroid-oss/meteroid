import { useMutation } from '@connectrpc/connect-query'
import { useState } from 'react'

import { requestFeatures } from '@/rpc/portal/customer/v1/customer-PortalCustomerService_connectquery'

import { compactNumber } from '../format'
import { useInvalidatePortal } from '../hooks'
import { requestedLimit } from '../limits'
import { Modal, ModalCloseButton, PButton } from '../primitives'
import { customerError, errorStyle, fieldStyle, labelStyle } from '../walletFormat'

import type { UsageLimitStatus } from '@/rpc/portal/customer/v1/models_pb'

/** Asks the merchant for a higher limit: the new limit and an optional message. */
export const RequestMoreModal = ({
  limit,
  onClose,
}: {
  limit: UsageLimitStatus
  onClose: () => void
}) => {
  const invalidatePortal = useInvalidatePortal()
  const request = useMutation(requestFeatures)
  const [value, setValue] = useState('')
  const [message, setMessage] = useState('')
  const [requestedBy, setRequestedBy] = useState('')
  const [error, setError] = useState<string>()
  const [sent, setSent] = useState(false)

  const submit = async () => {
    const requested = requestedLimit(value)
    if (!requested) {
      setError('Enter a number, or "unlimited"')
      return
    }
    setError(undefined)
    try {
      await request.mutateAsync({
        features: [{ featureId: limit.id, value: requested }],
        message: message.trim(),
        requestedBy: requestedBy.trim() || undefined,
      })
      setSent(true)
      void invalidatePortal()
    } catch (cause) {
      setError(customerError(cause, 'The request could not be sent.'))
    }
  }

  const close = () => !request.isPending && onClose()

  return (
    <Modal open onClose={close} maxWidth={420}>
      <div
        style={{
          padding: '20px 22px 16px',
          borderBottom: '1px solid var(--mtp-border)',
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
        }}
      >
        <span style={{ fontSize: 16, fontWeight: 600, letterSpacing: '-0.02em' }}>
          Request more {limit.name}
        </span>
        <ModalCloseButton onClose={close} />
      </div>
      {sent ? (
        <div style={{ padding: 22, display: 'flex', flexDirection: 'column', gap: 16 }}>
          <p style={{ fontSize: 13, margin: 0 }}>
            Request sent. You will hear back once it has been reviewed.
          </p>
          <div style={{ display: 'flex', justifyContent: 'flex-end' }}>
            <PButton onClick={onClose}>Done</PButton>
          </div>
        </div>
      ) : (
        <form
          onSubmit={event => {
            event.preventDefault()
            void submit()
          }}
          style={{ padding: 22, display: 'flex', flexDirection: 'column', gap: 14 }}
        >
          <label style={{ display: 'flex', flexDirection: 'column', gap: 7 }}>
            <span style={labelStyle}>New limit (now {compactNumber(limit.limit)})</span>
            <input
              style={fieldStyle}
              value={value}
              onChange={e => {
                setValue(e.target.value)
                setError(undefined)
              }}
              placeholder="e.g. 50000 or unlimited"
              inputMode="decimal"
              autoComplete="off"
              aria-invalid={!!error}
            />
          </label>
          <label style={{ display: 'flex', flexDirection: 'column', gap: 7 }}>
            <span style={labelStyle}>Your email (optional)</span>
            <input
              style={fieldStyle}
              type="email"
              value={requestedBy}
              onChange={e => setRequestedBy(e.target.value)}
              autoComplete="email"
              maxLength={320}
            />
          </label>
          <label style={{ display: 'flex', flexDirection: 'column', gap: 7 }}>
            <span style={labelStyle}>Message (optional)</span>
            <textarea
              style={{ ...fieldStyle, minHeight: 80, resize: 'vertical' }}
              value={message}
              onChange={e => setMessage(e.target.value)}
              maxLength={2000}
            />
          </label>
          {error && (
            <span role="alert" style={errorStyle}>
              {error}
            </span>
          )}
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8 }}>
            <PButton variant="secondary" onClick={close}>
              Cancel
            </PButton>
            <PButton type="submit" loading={request.isPending}>
              Send request
            </PButton>
          </div>
        </form>
      )}
    </Modal>
  )
}
