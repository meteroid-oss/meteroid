import { timestampDate } from '@bufbuild/protobuf/wkt'
import { Badge } from '@md/ui'

import { parseAndFormatDate, parseAndFormatDateTime } from '@/lib/utils/date'

import { STATUS, itemAsk, itemName } from './model'

import type {
  FeatureRequestItem,
  FeatureRequestStatus,
} from '@/rpc/api/featurerequests/v1/models_pb'
import type { Timestamp } from '@bufbuild/protobuf/wkt'

export const day = (ts?: Timestamp) =>
  ts ? parseAndFormatDate(timestampDate(ts).toISOString()) : undefined

export const dateTime = (ts?: Timestamp) =>
  ts ? parseAndFormatDateTime(timestampDate(ts).toISOString()) : undefined

export const StatusBadge = ({ status }: { status: FeatureRequestStatus }) => (
  <Badge variant={STATUS[status].variant} size="sm">
    {STATUS[status].label}
  </Badge>
)

/** What was asked for, on one line: "SSO, Seats → 50, Pro Plan". */
export const ItemsSummary = ({ items }: { items: FeatureRequestItem[] }) => (
  <span className="flex min-w-0 flex-wrap gap-x-2 gap-y-0.5">
    {items.map(item => {
      const ask = itemAsk(item)
      return (
        <span key={item.id} className="whitespace-nowrap">
          {itemName(item)}
          {ask && <span className="text-muted-foreground"> {ask}</span>}
        </span>
      )
    })}
  </span>
)
