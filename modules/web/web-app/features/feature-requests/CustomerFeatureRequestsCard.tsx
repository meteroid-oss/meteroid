import { MessageSquarePlus } from 'lucide-react'
import { useState } from 'react'

import {
  AddButton,
  FrameEmptyState,
  FrameSkeleton,
  QuietButton,
  TabFrame,
  TabSection,
} from '@/features/customers/cards/TabSection'
import { IslandRow } from '@/features/pricing/lines/Island'
import { usePermissions } from '@/hooks/usePermissions'
import { useQuery } from '@/lib/connectrpc'
import { listFeatureRequests } from '@/rpc/api/featurerequests/v1/featurerequests-FeatureRequestsService_connectquery'

import { CreateFeatureRequestSheet } from './CreateFeatureRequestSheet'
import { FeatureRequestSheet } from './FeatureRequestSheet'
import { SOURCE } from './model'
import { ItemsSummary, StatusBadge, day } from './parts'

import type { FeatureRequest } from '@/rpc/api/featurerequests/v1/models_pb'

const SHOWN = 5

/** The customer's feature requests, newest first; each opens its sheet. */
export const CustomerFeatureRequestsCard = ({ customerId }: { customerId: string }) => {
  const canManage = usePermissions().has('customers:manage')
  const query = useQuery(listFeatureRequests, { customerId, limit: 20 })
  const [opened, setOpened] = useState<FeatureRequest>()
  const [creating, setCreating] = useState(false)
  const [showAll, setShowAll] = useState(false)
  const requests = query.data?.requests ?? []
  const shown = showAll ? requests : requests.slice(0, SHOWN)
  const add = () => setCreating(true)

  return (
    <TabSection
      title="Feature requests"
      actions={canManage && requests.length > 0 && <AddButton label="New request" onClick={add} />}
    >
      <TabFrame>
        {query.isLoading ? (
          <FrameSkeleton rows={2} />
        ) : query.error ? (
          <FrameEmptyState tone="destructive" title={query.error.rawMessage} />
        ) : requests.length === 0 ? (
          <FrameEmptyState
            icon={MessageSquarePlus}
            title="No feature requests"
            description="Requests for a feature, a trial or a higher limit show here."
            action={canManage && <AddButton label="New request" onClick={add} />}
          />
        ) : (
          shown.map(request => (
            <IslandRow
              key={request.id}
              title={<ItemsSummary items={request.items} />}
              meta={[SOURCE[request.source], day(request.createdAt)].join(' · ')}
              onActivate={() => setOpened(request)}
            >
              <StatusBadge status={request.status} />
            </IslandRow>
          ))
        )}
      </TabFrame>
      {requests.length > SHOWN && !showAll && (
        <QuietButton className="-my-1 self-start px-0" onClick={() => setShowAll(true)}>
          Show all
        </QuietButton>
      )}
      {opened && (
        <FeatureRequestSheet id={opened.id} initial={opened} onClose={() => setOpened(undefined)} />
      )}
      {creating && (
        <CreateFeatureRequestSheet customerId={customerId} onClose={() => setCreating(false)} />
      )}
    </TabSection>
  )
}
