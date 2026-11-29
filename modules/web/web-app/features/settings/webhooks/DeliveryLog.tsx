import { Button, Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@md/ui'
import { PaginationState } from '@tanstack/react-table'
import { RefreshCwIcon } from 'lucide-react'
import { useState } from 'react'

import { DeliveryTable } from '@/components/deliveries/DeliveryTable'
import { DELIVERY_STATUS_LABEL, DeliveryStatusBadge } from '@/features/settings/webhooks/badges'
import { useQuery } from '@/lib/connectrpc'
import { WebhookDeliveryStatusEnum } from '@/rpc/api/webhooksout/v1/models_pb'
import { listWebhookDeliveries } from '@/rpc/api/webhooksout/v1/webhooksout-WebhooksService_connectquery'

const ALL_STATUSES = 'ALL'
const PER_PAGE = 20

const STATUS_OPTIONS = [
  WebhookDeliveryStatusEnum.PENDING,
  WebhookDeliveryStatusEnum.IN_FLIGHT,
  WebhookDeliveryStatusEnum.SUCCEEDED,
  WebhookDeliveryStatusEnum.FAILED,
  WebhookDeliveryStatusEnum.CANCELLED,
]

interface Props {
  endpointId: string
  onOpen: (deliveryId: string) => void
}

/** Every event sent to one endpoint, newest first; a row opens the delivery sheet. */
export const DeliveryLog = ({ endpointId, onOpen }: Props) => {
  const [status, setStatus] = useState<string>(ALL_STATUSES)
  const [pagination, setPagination] = useState<PaginationState>({
    pageIndex: 0,
    pageSize: PER_PAGE,
  })

  const deliveriesQuery = useQuery(listWebhookDeliveries, {
    endpointId,
    status: status === ALL_STATUSES ? undefined : (Number(status) as WebhookDeliveryStatusEnum),
    pagination: { page: pagination.pageIndex, perPage: pagination.pageSize },
  })

  const deliveries = deliveriesQuery.data?.deliveries ?? []
  const totalCount = deliveriesQuery.data?.paginationMeta?.totalItems ?? 0

  return (
    <section className="space-y-3">
      <div className="flex items-center justify-between gap-2">
        <h3 className="text-sm font-medium">Delivery log</h3>
        <div className="flex items-center gap-2">
          <Select
            value={status}
            onValueChange={value => {
              setStatus(value)
              setPagination(prev => ({ ...prev, pageIndex: 0 }))
            }}
          >
            <SelectTrigger className="h-8 w-[160px]">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value={ALL_STATUSES}>All statuses</SelectItem>
              {STATUS_OPTIONS.map(option => (
                <SelectItem key={option} value={String(option)}>
                  {DELIVERY_STATUS_LABEL[option]}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <Button
            variant="ghost"
            size="sm"
            hasIcon
            onClick={() => deliveriesQuery.refetch()}
            disabled={deliveriesQuery.isFetching}
          >
            <RefreshCwIcon size={14} /> Refresh
          </Button>
        </div>
      </div>

      <DeliveryTable
        rows={deliveries.map(delivery => ({
          id: delivery.id,
          title: delivery.eventType,
          tag: delivery.manual
            ? delivery.eventType === 'webhook.test'
              ? 'test'
              : 'manual'
            : undefined,
          status: <DeliveryStatusBadge status={delivery.status} />,
          attempts: Number(delivery.attempts),
          response: delivery.lastResponseStatus,
          createdAt: delivery.createdAt,
        }))}
        isLoading={deliveriesQuery.isLoading}
        onOpen={onOpen}
        pagination={pagination}
        setPagination={setPagination}
        totalCount={totalCount}
      />
    </section>
  )
}
