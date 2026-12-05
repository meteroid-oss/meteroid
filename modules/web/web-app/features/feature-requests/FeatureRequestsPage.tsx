import { ConnectError } from '@connectrpc/connect'
import { callUnaryMethod, createConnectQueryKey, useTransport } from '@connectrpc/connect-query'
import {
  Button,
  Skeleton,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  Tabs,
  TabsList,
  TabsTrigger,
} from '@md/ui'
import { useInfiniteQuery } from '@tanstack/react-query'

import { Stat, StatStrip } from '@/components/StatStrip'
import { ListPageLayout, RefreshButton } from '@/components/layouts'
import { useMembers } from '@/features/accounts/hooks/useMembers'
import { CustomersTabs } from '@/features/customers/CustomersTabs'
import { useQueryState } from '@/hooks/useQueryState'
import { useQuery } from '@/lib/connectrpc'
import {
  getRequestDemand,
  listFeatureRequests,
} from '@/rpc/api/featurerequests/v1/featurerequests-FeatureRequestsService_connectquery'
import { FeatureRequestStatus } from '@/rpc/api/featurerequests/v1/models_pb'

import { FeatureRequestSheet } from './FeatureRequestSheet'
import { SOURCE, actorLabel, itemName, kindLabel } from './model'
import { ItemsSummary, StatusBadge, day } from './parts'

const PAGE_SIZE = 50

const TABS = [
  { value: 'open', label: 'Open', statuses: [FeatureRequestStatus.OPEN] },
  { value: 'accepted', label: 'Accepted', statuses: [FeatureRequestStatus.ACCEPTED] },
  { value: 'declined', label: 'Declined', statuses: [FeatureRequestStatus.DECLINED] },
  { value: 'all', label: 'All', statuses: [] },
]

/** Customers › Feature requests: what customers asked for, open ones first to answer. */
export const FeatureRequestsPage = () => {
  const [tabParam, setTab] = useQueryState('status', 'open')
  const tab = TABS.find(t => t.value === tabParam) ?? TABS[0]
  const [openId, setOpenId] = useQueryState('request', '')
  const { byId } = useMembers()

  const transport = useTransport()
  const input = { statuses: tab.statuses, limit: PAGE_SIZE }
  const query = useInfiniteQuery({
    queryKey: createConnectQueryKey({
      schema: listFeatureRequests,
      input,
      transport,
      cardinality: 'infinite',
    }),
    queryFn: ({ pageParam, signal }) =>
      callUnaryMethod(transport, listFeatureRequests, { ...input, before: pageParam }, { signal }),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: page => (page.hasMore ? page.requests.at(-1)?.id : undefined),
  })
  const requests = query.data?.pages.flatMap(page => page.requests) ?? []
  const opened = requests.find(r => r.id === openId)

  return (
    <ListPageLayout
      title="Customers"
      tabs={<CustomersTabs />}
      toolbar={
        <Tabs value={tab.value} onValueChange={setTab}>
          <TabsList variant="ghost">
            {TABS.map(t => (
              <TabsTrigger key={t.value} value={t.value}>
                {t.label}
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
      }
      toolbarTrailing={
        <RefreshButton isLoading={query.isFetching} onClick={() => query.refetch()} />
      }
    >
      <MostRequested />
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>Customer</TableHead>
            <TableHead>Requested</TableHead>
            <TableHead>Source</TableHead>
            <TableHead>Requested by</TableHead>
            <TableHead>Created</TableHead>
            {tab.value !== 'open' && <TableHead>Status</TableHead>}
          </TableRow>
        </TableHeader>
        <TableBody>
          {query.isLoading ? (
            Array.from({ length: 4 }, (_, i) => (
              <TableRow key={i}>
                <TableCell colSpan={6}>
                  <Skeleton className="h-4 w-full" />
                </TableCell>
              </TableRow>
            ))
          ) : query.error ? (
            <TableRow>
              <TableCell colSpan={6} className="h-14 text-sm text-destructive">
                {ConnectError.from(query.error).rawMessage}
              </TableCell>
            </TableRow>
          ) : requests.length === 0 ? (
            <TableRow>
              <TableCell colSpan={6} className="h-14 text-sm text-muted-foreground">
                {tab.value === 'open' ? 'No open request.' : 'No request here.'}
              </TableCell>
            </TableRow>
          ) : (
            requests.map(request => (
              <TableRow
                key={request.id}
                className="cursor-pointer"
                tabIndex={0}
                onClick={() => setOpenId(request.id)}
                onKeyDown={e => e.key === 'Enter' && setOpenId(request.id)}
              >
                <TableCell className="font-medium">{request.customerName}</TableCell>
                <TableCell className="max-w-[360px]">
                  <ItemsSummary items={request.items} />
                </TableCell>
                <TableCell>{SOURCE[request.source]}</TableCell>
                <TableCell className="text-muted-foreground">
                  {request.requestedBy ??
                    actorLabel(request.createdBy, id => byId.get(id)?.displayName) ??
                    '—'}
                </TableCell>
                <TableCell className="whitespace-nowrap text-muted-foreground">
                  {day(request.createdAt)}
                </TableCell>
                {tab.value !== 'open' && (
                  <TableCell>
                    <StatusBadge status={request.status} />
                  </TableCell>
                )}
              </TableRow>
            ))
          )}
        </TableBody>
      </Table>
      {query.hasNextPage && (
        <div className="flex justify-center p-3">
          <Button
            variant="secondary"
            size="sm"
            disabled={query.isFetchingNextPage}
            onClick={() => query.fetchNextPage()}
          >
            Load more
          </Button>
        </div>
      )}
      {openId && <FeatureRequestSheet id={openId} initial={opened} onClose={() => setOpenId('')} />}
    </ListPageLayout>
  )
}

const MostRequested = () => {
  const query = useQuery(getRequestDemand, { limit: 5 })
  const demand = (query.data?.demand ?? []).filter(d => d.open > 0n)
  if (demand.length === 0) return null
  return (
    <div className="shrink-0 p-3">
      <StatStrip label="Most requested">
        {demand.map(d => (
          <Stat
            key={d.target?.id}
            label={itemName(d)}
            value={Number(d.open)}
            hint={[kindLabel(d), `${d.customers} ${d.customers === 1n ? 'customer' : 'customers'}`]
              .filter(Boolean)
              .join(' · ')}
          />
        ))}
      </StatStrip>
    </div>
  )
}
