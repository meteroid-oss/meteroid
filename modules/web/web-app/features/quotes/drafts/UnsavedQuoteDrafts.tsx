import { createConnectQueryKey, skipToken, useMutation } from '@connectrpc/connect-query'
import { Button, Input, Popover, PopoverContent, PopoverTrigger, cn } from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { differenceInMinutes, formatDistanceToNow } from 'date-fns'
import { FileClock, X } from 'lucide-react'
import { useState } from 'react'
import { Link } from 'react-router'
import { toast } from 'sonner'

import { useMembers } from '@/features/accounts/hooks/useMembers'
import { CustomerAvatar } from '@/features/customers/CustomerAvatar'
import {
  localDraftKey,
  removeLocalDraft,
  useLocalDraftScope,
} from '@/features/quotes/editor/localDraft'
import { useBasePath } from '@/hooks/useBasePath'
import { useDebounceValue } from '@/hooks/useDebounce'
import { useQuery } from '@/lib/connectrpc'
import {
  deleteQuoteDraft,
  listQuoteDrafts,
} from '@/rpc/api/quotes/v1/quotes-QuotesService_connectquery'
import { parseUtc } from '@/utils/date'
import { useConfirmationModal } from 'providers/ConfirmationProvider'

import type { QuoteDraftSummary } from '@/rpc/api/quotes/v1/models_pb'

const SHOWN = 5
// The most recent drafts loaded: older ones are found by searching.
const LOADED = 20

const shortAge = (date: Date) => {
  const minutes = differenceInMinutes(new Date(), date)
  if (minutes < 1) return 'now'
  if (minutes < 60) return `${minutes}m`
  if (minutes < 60 * 24) return `${Math.floor(minutes / 60)}h`
  return `${Math.floor(minutes / (60 * 24))}d`
}

const draftName = (draft: QuoteDraftSummary) =>
  draft.customerName || draft.label || 'Untitled quote'

/** New quotes someone started and never created, one per customer, newest first. */
export const UnsavedQuoteDrafts = () => {
  const basePath = useBasePath()
  const scope = useLocalDraftScope()
  const queryClient = useQueryClient()
  const confirm = useConfirmationModal()
  const { byId } = useMembers()
  const draftsQuery = useQuery(listQuoteDrafts, { pagination: { page: 0, perPage: LOADED } })
  const [search, setSearch] = useState('')
  const debouncedSearch = useDebounceValue(search.trim(), 250)
  const searchQuery = useQuery(
    listQuoteDrafts,
    debouncedSearch
      ? { search: debouncedSearch, pagination: { page: 0, perPage: LOADED } }
      : skipToken
  )

  const discard = useMutation(deleteQuoteDraft, {
    onSuccess: async (response, request) => {
      if (response.changed) {
        toast.info('This draft was edited since: it was kept.')
      } else if (request.id) {
        removeLocalDraft(localDraftKey(scope, { draftId: request.id }))
      }
      await queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({ schema: listQuoteDrafts, cardinality: undefined }),
      })
    },
    onError: error => toast.error(`Failed to discard the draft: ${error.message}`),
  })

  const drafts = draftsQuery.data?.drafts ?? []
  const total = draftsQuery.data?.paginationMeta?.totalItems ?? drafts.length
  if (drafts.length === 0) return null

  const describe = (draft: QuoteDraftSummary) => {
    const author = draft.updatedBy ? byId.get(draft.updatedBy)?.displayName : undefined
    const edited = formatDistanceToNow(parseUtc(draft.updatedAt), { addSuffix: true })
    return `${draft.label || draftName(draft)}, edited ${edited}${author ? ` by ${author}` : ''}`
  }

  const askDiscard = (draft: QuoteDraftSummary) =>
    confirm(
      () => discard.mutate({ id: draft.id, expectedVersion: draft.version }),
      {
        header: 'Discard this draft?',
        message: `The unsaved quote for ${draftName(draft)} is removed.`,
      },
      { buttonLabel: 'Discard draft', danger: true }
    )

  const resumeHref = (draft: QuoteDraftSummary) => `${basePath}/quotes/create?draft=${draft.id}`
  const shown = drafts.slice(0, SHOWN)
  const more = drafts.slice(SHOWN)
  const listed = debouncedSearch ? (searchQuery.data?.drafts ?? []) : more
  const unlisted = debouncedSearch
    ? (searchQuery.data?.paginationMeta?.totalItems ?? 0) - listed.length
    : total - drafts.length
  const hint = debouncedSearch
    ? searchQuery.isFetching
      ? undefined
      : listed.length === 0
        ? 'No draft matches.'
        : unlisted > 0 &&
          `${unlisted} more ${unlisted === 1 ? 'match' : 'matches'}: refine the search.`
    : unlisted > 0 &&
      `${unlisted} older ${unlisted === 1 ? 'draft' : 'drafts'}: search to find them.`

  return (
    // Framed as the table under it: its hairline, its fill, its toolbar's 44px height.
    <div className="flex min-h-11 items-center gap-3 rounded-md border-[0.5px] border-foreground/12 bg-card-table py-[7px] pl-3 pr-2">
      <span className="flex shrink-0 items-center gap-1.5 text-xs font-medium text-muted-foreground">
        <FileClock className="size-3.5" />
        Unsaved drafts
      </span>
      <div className="flex min-w-0 flex-1 items-center gap-1.5">
        {shown.map(draft => (
          <DraftChip
            key={draft.id}
            draft={draft}
            href={resumeHref(draft)}
            title={describe(draft)}
            disabled={discard.isPending}
            onDiscard={() => askDiscard(draft)}
          />
        ))}
        {total > SHOWN && (
          <Popover onOpenChange={open => !open && setSearch('')}>
            <PopoverTrigger asChild>
              <Button size="sm" variant="ghost" className="h-7 shrink-0 px-2 text-xs">
                +{total - SHOWN} more
              </Button>
            </PopoverTrigger>
            <PopoverContent align="start" className="flex w-72 flex-col gap-1 p-1.5">
              <Input
                autoFocus
                value={search}
                onChange={e => setSearch(e.target.value)}
                placeholder="Search customers…"
                className="mb-1 h-8 text-xs"
              />
              <div className="flex max-h-72 flex-col gap-1 overflow-y-auto">
                {listed.map(draft => (
                  <DraftChip
                    key={draft.id}
                    draft={draft}
                    href={resumeHref(draft)}
                    title={describe(draft)}
                    disabled={discard.isPending}
                    onDiscard={() => askDiscard(draft)}
                    className="h-8 max-w-none shrink-0 border-transparent bg-transparent"
                  />
                ))}
              </div>
              {hint && <p className="px-1.5 py-1 text-xs text-muted-foreground">{hint}</p>}
            </PopoverContent>
          </Popover>
        )}
      </div>
    </div>
  )
}

const DraftChip = ({
  draft,
  href,
  title,
  disabled,
  onDiscard,
  className,
}: {
  draft: QuoteDraftSummary
  href: string
  title: string
  disabled: boolean
  onDiscard: () => void
  className?: string
}) => (
  <div
    className={cn(
      'group flex h-7 min-w-0 max-w-52 shrink items-center rounded-md border-[0.5px] border-foreground/12 pr-0.5 text-xs transition-colors hover:bg-foreground/[0.05]',
      className
    )}
  >
    <Link
      to={href}
      title={`Resume: ${title}`}
      className="flex h-full min-w-0 flex-1 items-center gap-1.5 pl-1"
    >
      <CustomerAvatar name={draftName(draft)} className="size-5 rounded text-[9px]" />
      <span className="truncate font-medium">{draftName(draft)}</span>
      <span className="shrink-0 text-muted-foreground">{shortAge(parseUtc(draft.updatedAt))}</span>
    </Link>
    <button
      type="button"
      aria-label={`Discard the draft for ${draftName(draft)}`}
      disabled={disabled}
      onClick={onDiscard}
      className="ml-0.5 rounded p-0.5 text-muted-foreground opacity-0 transition-opacity hover:text-foreground focus-visible:opacity-100 group-hover:opacity-100"
    >
      <X className="size-3" />
    </button>
  </div>
)
