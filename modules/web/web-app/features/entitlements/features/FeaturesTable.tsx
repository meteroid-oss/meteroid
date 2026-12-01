import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@md/ui'
import { UseQueryResult } from '@tanstack/react-query'
import { ColumnDef, PaginationState } from '@tanstack/react-table'
import {
  ArchiveIcon,
  ArchiveRestoreIcon,
  MoreVerticalIcon,
  PencilIcon,
  PowerIcon,
} from 'lucide-react'
import { useMemo } from 'react'
import { useNavigate } from 'react-router'

import { Gate } from '@/components/Gate'
import { StandardTable } from '@/components/table/StandardTable'
import { FeatureStatusBadge } from '@/features/entitlements/features/FeatureStatusBadge'
import { KindCell } from '@/features/entitlements/features/featureKind'
import { appliesPerLabel, clausesOf } from '@/features/entitlements/model'
import { productRows } from '@/features/entitlements/productGroups'
import { plainValue } from '@/features/entitlements/rows/grantDisplay'
import { useResourceTypes } from '@/features/resources/hooks'
import { ListFeaturesResponse } from '@/rpc/api/entitlements/v1/entitlements_pb'
import { Entitlement, Feature, FeatureStatus } from '@/rpc/api/entitlements/v1/models_pb'
import { parseAndFormatDate } from '@/utils/date'

interface Props {
  query: UseQueryResult<ListFeaturesResponse>
  pagination: PaginationState
  setPagination: React.Dispatch<React.SetStateAction<PaginationState>>
  onAction: (feature: Feature, target: FeatureStatus) => void
  groupByProduct: boolean
}

export const FeaturesTable = ({
  query,
  pagination,
  setPagination,
  onAction,
  groupByProduct,
}: Props) => {
  const navigate = useNavigate()
  const { byId: typesById, hasTypes, all: types } = useResourceTypes()
  const features = query.data?.features
  const totalItems = query.data?.paginationMeta?.totalItems ?? 0

  // One page of a longer list keeps its header: the next page may hold another product.
  const grouped = useMemo(() => {
    const page = withGroupsTogether(features ?? [])
    if (!groupByProduct) return { rows: page, groupOf: undefined }
    return productRows(page, f => f.product, { force: totalItems > page.length })
  }, [features, groupByProduct, totalItems])
  const subGroupOf = useMemo(() => {
    const counts = new Map<string, number>()
    for (const f of features ?? []) {
      if (f.group) counts.set(groupKey(f), (counts.get(groupKey(f)) ?? 0) + 1)
    }
    return (f: Feature) =>
      f.group ? { key: groupKey(f), label: `${f.group} · ${counts.get(groupKey(f))}` } : undefined
  }, [features])
  const showProduct = !grouped.groupOf && (features ?? []).some(f => f.product)

  const columns = useMemo<ColumnDef<Feature>[]>(
    () => [
      {
        id: 'name',
        header: 'Name',
        cell: ({ row }) => (
          <div className="flex min-w-0 flex-col">
            <span className="flex min-w-0 items-baseline gap-2">
              <span className="truncate text-sm font-medium">{row.original.name}</span>
              {/* Faded in, its room kept: the columns don't move on hover. */}
              <span className="shrink-0 font-mono text-[11px] text-muted-foreground opacity-0 transition-opacity group-hover:opacity-100">
                {row.original.code}
              </span>
            </span>
            {row.original.description && (
              <span className="max-w-xs truncate text-xs text-muted-foreground">
                {row.original.description}
              </span>
            )}
          </div>
        ),
      },
      {
        id: 'kind',
        header: 'Kind',
        cell: ({ row }) => <KindCell feature={row.original} />,
      },
      ...(hasTypes
        ? [
            {
              id: 'appliesPer',
              header: 'Applies per',
              cell: ({ row }) => (
                <span className="text-sm">{appliesPerLabel(row.original, typesById)}</span>
              ),
            } satisfies ColumnDef<Feature>,
          ]
        : []),
      ...(!showProduct
        ? []
        : [
            {
              id: 'product',
              header: 'Product',
              cell: ({ row }) => (
                <span className="text-sm text-muted-foreground">
                  {row.original.product?.name ?? '—'}
                </span>
              ),
            } satisfies ColumnDef<Feature>,
          ]),
      {
        id: 'everyone',
        header: 'Everyone',
        cell: ({ row }) => (
          <DefaultCell feature={row.original} rows={defaultRows(row.original, 'everyone')} />
        ),
      },
      {
        id: 'default',
        header: 'Where held',
        cell: ({ row }) => (
          <DefaultCell
            feature={row.original}
            rows={defaultRows(row.original, 'held')}
            emptyText={
              defaultRows(row.original, 'everyone').length === 0 ? 'Granted by plans' : '—'
            }
          />
        ),
      },
      {
        id: 'status',
        header: 'Status',
        cell: ({ row }) => <FeatureStatusBadge status={row.original.status} />,
      },
      {
        id: 'created_at',
        header: 'Created',
        cell: ({ row }) => (
          <span className="text-sm text-muted-foreground">
            {parseAndFormatDate(row.original.createdAt)}
          </span>
        ),
      },
      {
        id: 'actions',
        header: '',
        meta: { skipLink: true },
        cell: ({ row }) => {
          const f = row.original
          const archived = f.status === FeatureStatus.ARCHIVED
          return (
            <Gate perm="catalog:manage">
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button
                    variant="ghost"
                    size="icon"
                    className="h-8 w-8 text-faint-foreground hover:text-foreground"
                    aria-label="Actions"
                    onClick={e => e.stopPropagation()}
                  >
                    <MoreVerticalIcon size={16} />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" onClick={e => e.stopPropagation()}>
                  {archived ? (
                    <DropdownMenuItem onClick={() => onAction(f, FeatureStatus.ACTIVE)}>
                      <ArchiveRestoreIcon size={16} className="mr-2" />
                      Restore
                    </DropdownMenuItem>
                  ) : (
                    <>
                      <DropdownMenuItem onClick={() => navigate(`edit/${f.id}`)}>
                        <PencilIcon size={16} className="mr-2" />
                        Edit
                      </DropdownMenuItem>
                      <DropdownMenuItem
                        onClick={() =>
                          onAction(
                            f,
                            f.status === FeatureStatus.ACTIVE
                              ? FeatureStatus.DISABLED
                              : FeatureStatus.ACTIVE
                          )
                        }
                      >
                        <PowerIcon size={16} className="mr-2" />
                        {f.status === FeatureStatus.ACTIVE ? 'Disable' : 'Enable'}
                      </DropdownMenuItem>
                      <DropdownMenuItem onClick={() => onAction(f, FeatureStatus.ARCHIVED)}>
                        <ArchiveIcon size={16} className="mr-2" />
                        Archive
                      </DropdownMenuItem>
                    </>
                  )}
                </DropdownMenuContent>
              </DropdownMenu>
            </Gate>
          )
        },
      },
    ],
    [onAction, hasTypes, typesById, navigate, showProduct]
  )

  return (
    <StandardTable
      tableKey="features"
      // With one resource type, which it applies per is a view option, not a column.
      defaultHidden={types.length > 1 ? [] : ['appliesPer']}
      columns={columns}
      data={grouped.rows}
      pagination={pagination}
      setPagination={setPagination}
      totalCount={query.data?.paginationMeta?.totalItems ?? 0}
      isLoading={query.isLoading}
      emptyMessage="No features"
      rowLink={row => row.original.id}
      rowClassName={() => 'group'}
      groupBy={grouped.groupOf}
      subGroupBy={subGroupOf}
    />
  )
}

const groupKey = (f: Feature) => `${f.product?.id ?? ''}:${f.group}`

/** The page in its order, each group's features brought up to its first one. */
const withGroupsTogether = (features: Feature[]): Feature[] => {
  const members = new Map<string, Feature[]>()
  for (const f of features) {
    if (f.group) members.set(groupKey(f), [...(members.get(groupKey(f)) ?? []), f])
  }
  const placed = new Set<string>()
  return features.flatMap(f => {
    if (!f.group) return [f]
    if (placed.has(groupKey(f))) return []
    placed.add(groupKey(f))
    return members.get(groupKey(f)) ?? []
  })
}

const defaultRows = (feature: Feature, reach: 'everyone' | 'held') =>
  feature.defaults.filter(
    r => (r.entity?.EntityId.case === 'featureEveryoneId') === (reach === 'everyone')
  )

/** Default rows as one line: the value, or how many conditioned rows there are. */
const DefaultCell = ({
  feature,
  rows,
  emptyText = '—',
}: {
  feature: Feature
  rows: Entitlement[]
  emptyText?: string
}) => {
  if (rows.length === 0) return <span className="text-sm text-muted-foreground">{emptyText}</span>
  const plain = rows.find(r => Object.keys(clausesOf(r.condition)).length === 0)
  const text = plain ? plainValue(plain.value, feature) : `${rows.length} conditioned`
  const more = plain && rows.length > 1 ? ` +${rows.length - 1}` : ''
  return <span className="text-sm">{text + more}</span>
}
