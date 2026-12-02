import { AlertTriangle } from 'lucide-react'

import { useQuery } from '@/lib/connectrpc'
import { formatQuantity } from '@/lib/utils/format'
import { getRejectedEventsSummary } from '@/rpc/api/events/v1/events-EventsService_connectquery'
import { RejectedEventReason } from '@/rpc/api/stats/v1/home_pb'

const REASON_LABELS: Record<RejectedEventReason, string> = {
  [RejectedEventReason.UNKNOWN_CUSTOMER]: 'Unknown customer',
  [RejectedEventReason.INVALID_TIMESTAMP]: 'Invalid timestamp',
  [RejectedEventReason.INVALID_EVENT]: 'Invalid event',
  [RejectedEventReason.OTHER]: 'Other',
}

/** Events refused at ingestion over the last 24 hours; nothing when none were. */
export const RejectedEventsNotice = () => {
  const query = useQuery(getRejectedEventsSummary, {})
  const total = Number(query.data?.total ?? 0)

  if (total === 0) return null

  return (
    <div className="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-1 border-b-[0.5px] border-foreground/[0.102] bg-warning/5 px-3 py-2 text-[13px]">
      <AlertTriangle size={14} className="shrink-0 text-warning" aria-hidden />
      <span className="font-medium">
        {total === 1 ? '1 event' : `${formatQuantity(total)} events`} rejected in the last 24 h
      </span>
      <span className="min-w-0 flex-1 truncate text-muted-foreground">
        {(query.data?.reasons ?? [])
          .map(r => `${REASON_LABELS[r.reason]} ${formatQuantity(Number(r.count))}`)
          .join(' · ')}
      </span>
    </div>
  )
}
