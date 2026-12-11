import { useCallback, useState } from 'react'

import { ListPageLayout, ListToolbarSearch, RefreshButton } from '@/components/layouts'
import { CreditNotesTable } from '@/features/creditNotes'
import { useCustomPropertyColumns } from '@/features/customproperties/useCustomPropertyColumns'
import { FilterBar, optionField } from '@/features/filters/FilterBar'
import { useEntityFilters } from '@/features/filters/useEntityFilters'
import { useRequestFilters } from '@/features/filters/useRequestFilters'
import { InvoicesTabs } from '@/features/invoices/InvoicesTabs'
import { ViewsBar } from '@/features/listviews/ViewsBar'
import { useSavedViews } from '@/features/listviews/useSavedViews'
import { useDebounceValue } from '@/hooks/useDebounce'
import { enumSerde, useQueryState } from '@/hooks/useQueryState'
import { useListPagination, useResetPageOnChange } from '@/hooks/useTablePreferences'
import { useQuery } from '@/lib/connectrpc'
import { sortingStateToOrderBy } from '@/lib/utils/sorting'
import { listCreditNotes } from '@/rpc/api/creditnotes/v1/creditnotes-CreditNotesService_connectquery'
import { CreditNoteStatus } from '@/rpc/api/creditnotes/v1/models_pb'
import { CustomPropertyEntityType } from '@/rpc/api/customproperties/v1/models_pb'
import { EntityListType } from '@/rpc/api/listviews/v1/models_pb'

import type { SortingState } from '@tanstack/react-table'

const statusSerde = enumSerde(CreditNoteStatus)

const DEFAULT_SORTING: SortingState = [{ id: 'created_at', desc: true }]
// URL params captured by saved views as quick filters.
const QUICK_KEYS = ['status']

const STATUS_FIELD = optionField(
  'status',
  'Status',
  [
    { label: 'Draft', value: String(CreditNoteStatus.DRAFT) },
    { label: 'Finalized', value: String(CreditNoteStatus.FINALIZED) },
    { label: 'Voided', value: String(CreditNoteStatus.VOIDED) },
  ],
  { multi: false }
)

export const CreditNotes = () => {
  const [text, setText] = useState('')
  const debouncedText = useDebounceValue(text, 400)
  const [status, setStatus] = useQueryState<CreditNoteStatus | undefined>(
    'status',
    undefined,
    statusSerde
  )

  const [pagination, setPagination] = useListPagination()

  const [sorting, setSorting] = useState<SortingState>(DEFAULT_SORTING)
  const [filters, setFilters] = useEntityFilters()
  const requestFilters = useRequestFilters(CustomPropertyEntityType.CREDIT_NOTE, filters)
  const { hiddenIds: cpHiddenIds } = useCustomPropertyColumns(CustomPropertyEntityType.CREDIT_NOTE)
  const savedViews = useSavedViews({
    listType: EntityListType.CREDIT_NOTE,
    quickKeys: QUICK_KEYS,
    filters,
    sorting,
    setSorting,
    defaultSorting: DEFAULT_SORTING,
    tableKey: 'credit_notes',
    defaultHidden: cpHiddenIds,
  })
  const queryEnabled = savedViews.ready && requestFilters.ready

  useResetPageOnChange(setPagination, [debouncedText, status, filters])

  const handleSortingChange = useCallback(
    (updaterOrValue: SortingState | ((old: SortingState) => SortingState)) => {
      setSorting(prev =>
        typeof updaterOrValue === 'function' ? updaterOrValue(prev) : updaterOrValue
      )
      setPagination(prev => ({ ...prev, pageIndex: 0 }))
    },
    [setPagination]
  )

  const creditNotesQuery = useQuery(
    listCreditNotes,
    {
      orderBy: sortingStateToOrderBy(sorting),
      search: debouncedText || undefined,
      status,
      filters: requestFilters.protoFilters,
      pagination: {
        perPage: pagination.pageSize,
        page: pagination.pageIndex,
      },
    },
    { enabled: queryEnabled }
  )

  const data = creditNotesQuery.data?.creditNotes ?? []
  const count = creditNotesQuery.data?.paginationMeta?.totalItems ?? 0
  const isLoading = creditNotesQuery.isLoading || !queryEnabled

  return (
    <ListPageLayout
      title="Invoices"
      tabs={<InvoicesTabs />}
      footer={<ViewsBar views={savedViews} entityLabel="credit notes" />}
      toolbar={
        <>
          <ListToolbarSearch value={text} onChange={setText} placeholder="Search credit notes" />
          <FilterBar
            entityType={CustomPropertyEntityType.CREDIT_NOTE}
            filters={filters}
            onChange={setFilters}
            local={[
              {
                field: STATUS_FIELD,
                values: status !== undefined ? [String(status)] : [],
                set: ([value]) =>
                  setStatus(value ? (Number(value) as CreditNoteStatus) : undefined),
              },
            ]}
            entityGroup="Properties"
          />
        </>
      }
      toolbarTrailing={
        <RefreshButton isLoading={isLoading} onClick={() => creditNotesQuery.refetch()} />
      }
    >
      <CreditNotesTable
        data={data}
        totalCount={count}
        totalIsLowerBound={creditNotesQuery.data?.paginationMeta?.totalIsLowerBound}
        pagination={pagination}
        setPagination={setPagination}
        isLoading={isLoading}
        sorting={sorting}
        onSortingChange={handleSortingChange}
        columnState={savedViews.columnState}
      />
    </ListPageLayout>
  )
}
