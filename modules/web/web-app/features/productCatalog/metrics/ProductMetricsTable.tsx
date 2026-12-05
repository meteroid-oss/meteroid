import { timestampDate } from '@bufbuild/protobuf/wkt'
import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import {
  Badge,
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { ColumnDef, OnChangeFn, PaginationState, SortingState } from '@tanstack/react-table'
import { ArchiveIcon, ArchiveRestoreIcon, CopyIcon, EditIcon, MoreVerticalIcon } from 'lucide-react'
import { FC, useMemo } from 'react'
import { useNavigate } from 'react-router'
import { toast } from 'sonner'

import { Gate } from '@/components/Gate'
import { StandardTable } from '@/components/table/StandardTable'
import { BillableMetricStatusBadge } from '@/features/productCatalog/metrics/BillableMetricStatusBadge'
import { useResourceTypes } from '@/features/resources/hooks'
import { useIsExpressOrganization } from '@/hooks/useIsExpressOrganization'
import {
  archiveBillableMetric,
  listBillableMetrics,
  unarchiveBillableMetric,
} from '@/rpc/api/billablemetrics/v1/billablemetrics-BillableMetricsService_connectquery'
import {
  Aggregation_AggregationType,
  BillableMetricMeta,
} from '@/rpc/api/billablemetrics/v1/models_pb'
import { parseAndFormatDate } from '@/utils/date'

export const aggregationTypeMapper: Record<Aggregation_AggregationType, string> = {
  [Aggregation_AggregationType.SUM]: 'sum',
  [Aggregation_AggregationType.MIN]: 'min',
  [Aggregation_AggregationType.MAX]: 'max',
  [Aggregation_AggregationType.MEAN]: 'mean',
  [Aggregation_AggregationType.LATEST]: 'latest',
  [Aggregation_AggregationType.COUNT]: 'count',
  [Aggregation_AggregationType.COUNT_DISTINCT]: 'distinct',
}
interface BillableMetricableProps {
  data: BillableMetricMeta[]
  pagination: PaginationState
  setPagination: OnChangeFn<PaginationState>
  totalCount: number
  sorting?: SortingState
  onSortingChange?: OnChangeFn<SortingState>
  isLoading?: boolean
}
export const BillableMetricTable: FC<BillableMetricableProps> = ({
  data,
  pagination,
  setPagination,
  totalCount,
  sorting,
  onSortingChange,
  isLoading,
}) => {
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const isExpress = useIsExpressOrganization()
  const { byId: types, hasTypes } = useResourceTypes()

  const archiveMutation = useMutation(archiveBillableMetric, {
    onSuccess: async () => {
      await queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: listBillableMetrics.parent,
          cardinality: undefined,
        }),
      })
      toast.success('Metric archived successfully')
    },
    onError: () => {
      toast.error('Failed to archive metric')
    },
  })

  const unarchiveMutation = useMutation(unarchiveBillableMetric, {
    onSuccess: async () => {
      await queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: listBillableMetrics.parent,
          cardinality: undefined,
        }),
      })
      toast.success('Metric unarchived successfully')
    },
    onError: () => {
      toast.error('Failed to unarchive metric')
    },
  })

  const handleArchive = (id: string) => {
    archiveMutation.mutate({ id })
  }

  const handleUnarchive = (id: string) => {
    unarchiveMutation.mutate({ id })
  }

  const columns = useMemo<ColumnDef<BillableMetricMeta>[]>(
    () => [
      {
        id: 'name',
        header: 'Name',
        accessorKey: 'name',
        // The row opens the metric, as every list: its name the row's primary, underlined on hover.
        cell: ({ row }) => <span className="font-medium">{row.original.name}</span>,
      },
      {
        header: 'Description',
        accessorKey: 'description',
        enableSorting: false,
      },
      {
        id: 'code',
        header: 'Event name',
        accessorKey: 'code',
      },
      {
        header: 'Aggregation',
        maxSize: 0.1,
        enableSorting: false,
        cell: c => (
          <code>
            {aggregationTypeMapper[c.row.original.aggregationType]}
            {c.row.original.aggregationKey && <>({c.row.original.aggregationKey})</>}
          </code>
        ),
      },
      ...(hasTypes
        ? [
            {
              id: 'attributed_to',
              header: 'Attributed to',
              enableSorting: false,
              cell: ({ row }: { row: { original: BillableMetricMeta } }) => {
                const a = row.original.attributedTo
                const type = a && types.get(a.resourceTypeId)
                return (
                  <Badge variant="secondary" size="sm" className="font-normal">
                    {a
                      ? `${type?.name ?? 'Resource'} · ${a.property ?? type?.keys[0] ?? ''}`
                      : 'Customer'}
                  </Badge>
                )
              },
            },
          ]
        : []),
      {
        id: 'created_at',
        header: 'Created',
        enableSorting: true,
        cell: ({ row }) => {
          const ts = row.original.createdAt
          if (!ts) return null
          return (
            <span className="text-sm text-muted-foreground">
              {parseAndFormatDate(timestampDate(ts).toISOString())}
            </span>
          )
        },
      },
      {
        header: 'Status',
        enableSorting: false,
        cell: ({ row }) => {
          const isArchived = !!row.original.archivedAt
          return (
            <div className="flex items-center gap-2">
              <BillableMetricStatusBadge isArchived={isArchived} hasSyncError={false} />
            </div>
          )
        },
      },

      ...(!isExpress
        ? [
            {
              accessorKey: 'id' as const,
              header: '',
              maxSize: 0.1,
              // Its menu, not the row's link.
              meta: { skipLink: true },
              enableSorting: false,
              cell: ({ row }: { row: { original: BillableMetricMeta } }) => {
                const isArchived = !!row.original.archivedAt
                return (
                  <Gate perm="catalog:manage">
                    <DropdownMenu>
                      <DropdownMenuTrigger asChild>
                        <Button
                          variant="ghost"
                          size="sm"
                          className="text-faint-foreground hover:text-foreground transition-colors"
                        >
                          <MoreVerticalIcon size={16} />
                        </Button>
                      </DropdownMenuTrigger>
                      <DropdownMenuContent align="end">
                        {!isArchived && (
                          <>
                            <DropdownMenuItem onClick={() => navigate(`edit/${row.original.id}`)}>
                              <EditIcon size={16} className="mr-2" />
                              Edit
                            </DropdownMenuItem>
                            <DropdownMenuItem
                              onClick={() =>
                                navigate('add-metric', {
                                  state: { sourceMetricId: row.original.id },
                                })
                              }
                            >
                              <CopyIcon size={16} className="mr-2" />
                              Duplicate
                            </DropdownMenuItem>
                            <DropdownMenuSeparator />
                          </>
                        )}
                        {isArchived ? (
                          <DropdownMenuItem onClick={() => handleUnarchive(row.original.id)}>
                            <ArchiveRestoreIcon size={16} className="mr-2" />
                            Unarchive
                          </DropdownMenuItem>
                        ) : (
                          <DropdownMenuItem onClick={() => handleArchive(row.original.id)}>
                            <ArchiveIcon size={16} className="mr-2" />
                            Archive
                          </DropdownMenuItem>
                        )}
                      </DropdownMenuContent>
                    </DropdownMenu>
                  </Gate>
                )
              },
            },
          ]
        : []),
    ],
    [isExpress, hasTypes, types]
  )

  return (
    <StandardTable
      tableKey="product_metrics"
      columns={columns}
      data={data}
      sortable={true}
      sorting={sorting}
      onSortingChange={onSortingChange}
      pagination={pagination}
      setPagination={setPagination}
      totalCount={totalCount}
      isLoading={isLoading}
      rowLink={row => `${row.original.id}`}
    />
  )
}
