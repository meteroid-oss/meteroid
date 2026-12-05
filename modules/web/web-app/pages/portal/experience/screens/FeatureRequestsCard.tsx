import { PortalFeatureRequestStatus } from '@/rpc/portal/customer/v1/models_pb'

import { compactNumber } from '../format'
import { useFeatureRequests } from '../hooks'
import { PanelCard, Pill } from '../primitives'
import { day } from '../walletFormat'

import type { StatusBadge } from '../format'
import type { PortalFeatureRequestItem } from '@/rpc/portal/customer/v1/models_pb'

const BADGE: Record<PortalFeatureRequestStatus, StatusBadge> = {
  [PortalFeatureRequestStatus.UNSPECIFIED]: { label: 'Sent', tone: 'neutral' },
  [PortalFeatureRequestStatus.OPEN]: { label: 'In review', tone: 'warn' },
  [PortalFeatureRequestStatus.ACCEPTED]: { label: 'Accepted', tone: 'ok' },
  [PortalFeatureRequestStatus.DECLINED]: { label: 'Declined', tone: 'neutral' },
}

const itemLabel = (item: PortalFeatureRequestItem) =>
  [
    item.name,
    item.value !== undefined &&
      (item.value === 'unlimited' ? 'unlimited' : `to ${compactNumber(item.value)}`),
    item.trialDays !== undefined && `${item.trialDays}-day trial`,
  ]
    .filter(Boolean)
    .join(' ')

/** What the customer asked the merchant for, and the merchant's reply. */
export const FeatureRequestsCard = () => {
  const requests = useFeatureRequests().data?.requests ?? []
  if (requests.length === 0) return null
  return (
    <PanelCard title="Your requests">
      <ul style={{ listStyle: 'none', margin: 0, padding: 0 }}>
        {requests.slice(0, 5).map((request, i) => (
          <li
            key={request.id}
            style={{
              display: 'flex',
              flexDirection: 'column',
              gap: 6,
              padding: '14px 20px',
              borderTop: i === 0 ? 'none' : '1px solid var(--mtp-border)',
            }}
          >
            <div
              style={{
                display: 'flex',
                justifyContent: 'space-between',
                alignItems: 'center',
                gap: 12,
              }}
            >
              <div style={{ display: 'flex', flexDirection: 'column', gap: 2, minWidth: 0 }}>
                <span style={{ fontSize: 13.5, fontWeight: 500 }}>
                  {request.items.map(itemLabel).join(', ')}
                </span>
                <span style={{ fontSize: 12, color: 'var(--mtp-text-3)' }}>
                  {day(request.createdAt)}
                </span>
              </div>
              <Pill badge={BADGE[request.status]} />
            </div>
            {request.reply && (
              <p
                style={{
                  margin: 0,
                  fontSize: 13,
                  color: 'var(--mtp-text-2)',
                  whiteSpace: 'pre-wrap',
                  borderLeft: '2px solid var(--mtp-border-2)',
                  paddingLeft: 10,
                }}
              >
                {request.reply}
              </p>
            )}
          </li>
        ))}
      </ul>
    </PanelCard>
  )
}
