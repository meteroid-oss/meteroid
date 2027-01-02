import { Button, Tabs, TabsContent, TabsList, TabsTrigger, cn } from '@md/ui'
import { useCallback, useState } from 'react'
import { Link } from 'react-router'

import { DetailPageFrame } from '@/components/layouts/DetailLayout'
import { Slot, hasSlot, placeAfter, slotItems, useVisibleItems } from '@/edition'
import { QuoteLineComments } from '@/edition/types'
import { QuoteView } from '@/features/quotes/QuoteView'
import { QuoteActivityCard } from '@/features/quotes/detail/QuoteActivityCard'
import { QuoteDetailHeader } from '@/features/quotes/detail/QuoteDetailHeader'
import { QuoteEvidence } from '@/features/quotes/detail/QuoteEvidence'
import { QuoteHistory, useUserLabel } from '@/features/quotes/detail/QuoteHistory'
import { QuoteInternalDetails } from '@/features/quotes/detail/QuoteInternalDetails'
import { QuoteSettingsTab } from '@/features/quotes/detail/QuoteSettingsTab'
import { QuoteSigners } from '@/features/quotes/detail/QuoteSigners'
import { pendingCountersignerFor } from '@/features/quotes/detail/signers'
import { QuoteActionDialogs, useQuoteActions } from '@/features/quotes/detail/useQuoteActions'
import { Band } from '@/features/subscriptions/SubscriptionAttention'
import { useBasePath } from '@/hooks/useBasePath'
import { entitlementCodes, useGate } from '@/hooks/useEntitlement'
import { useScrollFade } from '@/hooks/useScrollFade'
import { useQuery } from '@/lib/connectrpc'
import { customerDay } from '@/lib/utils/customerDay'
import { MinimumCommitment } from '@/rpc/api/plans/v1/models_pb'
import { getPlanWithVersionByVersionId } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'
import { DetailedQuote, QuoteStatus } from '@/rpc/api/quotes/v1/models_pb'
import { getQuoteApproval } from '@/rpc/api/quotes/v1/quotes-QuotesService_connectquery'
import { me } from '@/rpc/api/users/v1/users-UsersService_connectquery'
import { formatDateOnly, parseAndFormatDate } from '@/utils/date'

const useNoLineComments: QuoteLineComments['useLineComments'] = () => ({
  countByLine: {},
  canComment: false,
})

interface Props {
  quote: DetailedQuote
  onChanged: () => void
}

export const QuoteDetailView = ({ quote, onChanged }: Props) => {
  const q = quote.quote
  const quoteId = q?.id ?? ''
  const currentUserEmail = useQuery(me).data?.user?.email
  const basePath = useBasePath()
  const nameOf = useUserLabel()
  const actions = useQuoteActions(quote)

  // The term shown is the quote's own minimum when set, else the plan's: the one conversion applies.
  const planQuery = useQuery(
    getPlanWithVersionByVersionId,
    { localId: q?.planVersionId ?? '' },
    { enabled: Boolean(q?.planVersionId) }
  )
  const effectiveMinimum: MinimumCommitment | undefined =
    quote.minimumCommitment ?? planQuery.data?.plan?.version?.minimumCommitment
  const planName = planQuery.data?.plan?.plan?.name

  const approvalQuery = useQuery(getQuoteApproval, { quoteId }, { enabled: Boolean(quoteId) })

  const countersigner = pendingCountersignerFor(quote, currentUserEmail)
  const canCountersign = q?.status === QuoteStatus.PENDING && Boolean(countersigner)

  const [tab, setTab] = useState('document')
  const tabFade = useScrollFade<HTMLDivElement>()
  const [anchor, setAnchor] = useState<string | undefined>()
  const [focusRequest, setFocusRequest] = useState(0)
  const reply = useCallback((line?: string) => {
    setAnchor(line)
    setFocusRequest(n => n + 1)
  }, [])

  const useLineComments =
    slotItems('quoteDetail.lineComments')[0]?.useLineComments ?? useNoLineComments
  const lineComments = useLineComments(quote)
  const hasRail = hasSlot('quoteDetail.rail')

  // Revisions and the audit trail are CPQ; the signers keep who signed and when.
  const cpq = useGate(entitlementCodes.CPQ) === 'open'
  const moduleTabs = useVisibleItems(slotItems('quoteDetail.tabs'), { quote, onChanged })
  const tabList = placeAfter<{ id: string; label: string; after?: string }>(
    [
      { id: 'document', label: 'Document' },
      ...(cpq
        ? [
            { id: 'revisions', label: 'Revisions' },
            { id: 'audit', label: 'Audit trail' },
          ]
        : []),
      { id: 'settings', label: 'Settings' },
    ],
    moduleTabs,
    entry => entry.id
  )

  if (!q) return null

  const headerProps = {
    quote,
    planName,
    approval: approvalQuery.data,
    approvalLoading: approvalQuery.isLoading,
    canCountersign,
    actions,
    nameOf,
    onChanged,
  }

  return (
    // The top bar, then on the card surface the quote's header and, below it, the document with
    // the signers, discussion and activity beside it, as before.
    <DetailPageFrame header={<QuoteDetailHeader part="bar" {...headerProps} />}>
      <QuoteDetailHeader part="title" {...headerProps} />
      {/* On a wide screen, a divider between the document and the cards, from the one under the
          timeline down. */}
      <div className="flex w-full flex-1 flex-col gap-6 p-4 sm:p-6 lg:flex-row lg:items-stretch lg:gap-0 lg:p-0">
        {/* The document's column, a shade darker than the cards' so the sheet stands out. */}
        <div className="flex min-w-0 flex-1 flex-col gap-4 lg:bg-foreground/[0.025] lg:p-6 lg:dark:bg-black/20">
          {quote.signatureCodesUnavailable &&
            (q.status === QuoteStatus.DRAFT || q.status === QuoteStatus.PENDING) && (
              <Band
                variant="warning"
                title="Signers can't receive codes"
                actions={
                  <Button size="sm" variant="outline" asChild>
                    <Link to={`${basePath}/settings/emails`}>Email settings</Link>
                  </Button>
                }
              />
            )}
          <Slot name="quoteDetail.notices" quote={quote} onChanged={onChanged} onReply={reply} />
          {q.status === QuoteStatus.ACCEPTED &&
            q.conversionError &&
            !q.convertedToSubscriptionId && (
              <Band
                variant="destructive"
                title="The subscription could not be created"
                meta={
                  q.conversionFailedAt
                    ? `on ${parseAndFormatDate(q.conversionFailedAt)}`
                    : undefined
                }
                actions={
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={actions.pending.convert}
                    onClick={() => void actions.convert()}
                  >
                    {actions.pending.convert ? 'Retrying…' : 'Retry'}
                  </Button>
                }
              >
                <span className="block whitespace-pre-line">{q.conversionError}</span>
              </Band>
            )}
          {q.status === QuoteStatus.EXPIRED && (
            <Band
              variant="warning"
              title="Expired"
              meta={q.expiresAt ? `on ${formatDateOnly(customerDay(q.expiresAt))}` : undefined}
              actions={
                <Button
                  size="sm"
                  variant="outline"
                  disabled={actions.pending.duplicate}
                  onClick={() => void actions.duplicate()}
                >
                  Duplicate as a draft
                </Button>
              }
            >
              It can no longer be signed.
            </Band>
          )}
          {q.status === QuoteStatus.DECLINED && q.declineReason && (
            <Band
              variant="destructive"
              title="Declined"
              meta={q.declinedAt ? `on ${parseAndFormatDate(q.declinedAt)}` : undefined}
            >
              <span className="block whitespace-pre-line">{q.declineReason}</span>
            </Band>
          )}

          <Tabs value={tab} onValueChange={setTab}>
            <TabsList
              ref={tabFade.ref}
              variant="underline"
              aria-label="Quote views"
              className={cn(
                'w-full overflow-x-auto',
                tabFade.fadeLeft && 'scroll-fade-x-left',
                tabFade.fadeRight && 'scroll-fade-x-right'
              )}
            >
              {tabList.map(entry => (
                <TabsTrigger key={entry.id} value={entry.id}>
                  {entry.label}
                </TabsTrigger>
              ))}
            </TabsList>
            <TabsContent value="document" className="mt-6">
              <QuoteView
                // The document as a sheet on the page: lighter than it, square corners, a slight lift.
                className="rounded-none border-[0.5px] border-foreground/12 bg-background shadow-[0_1px_3px_rgba(0,0,0,0.08)] dark:bg-white/[0.08]"
                quote={quote}
                mode="detailed"
                minimumCommitment={effectiveMinimum}
                totals={quote.totals}
                offer={quote.offer?.document}
                commentCountByLine={lineComments.countByLine}
                onLineSelect={hasRail && lineComments.canComment ? line => reply(line) : undefined}
                selectedLine={anchor}
              />
            </TabsContent>
            {cpq && (
              <>
                <TabsContent value="revisions" className="mt-6">
                  <QuoteHistory quoteId={q.id} />
                </TabsContent>
                <TabsContent value="audit" className="mt-6">
                  <QuoteEvidence quoteId={q.id} />
                </TabsContent>
              </>
            )}
            <TabsContent value="settings" className="mt-6">
              <QuoteSettingsTab
                quote={quote}
                minimumCommitment={effectiveMinimum}
                planName={planName}
              />
            </TabsContent>
            {moduleTabs.map(({ id, Content }) => (
              <TabsContent key={id} value={id} className="mt-6">
                <Content quote={quote} onChanged={onChanged} />
              </TabsContent>
            ))}
          </Tabs>
        </div>

        <aside
          aria-label="Signers, discussion and activity"
          className="flex w-full flex-col gap-4 lg:w-[428px] lg:shrink-0 lg:border-l-[0.5px] lg:border-border lg:p-6"
        >
          <QuoteSigners
            quote={quote}
            currentUserEmail={currentUserEmail}
            onCountersign={canCountersign ? () => actions.setDialog('countersign') : undefined}
            onCopySigningLink={email => void actions.copySigningLink(email)}
            onRemind={person => actions.openSend({ name: person.name, email: person.email })}
            onChanged={onChanged}
          />
          <Slot
            name="quoteDetail.rail"
            quote={quote}
            onChanged={onChanged}
            anchor={anchor}
            onAnchorChange={setAnchor}
            focusRequest={focusRequest}
          />
          <QuoteActivityCard quoteId={q.id} />
          <QuoteInternalDetails quote={quote} nameOf={nameOf} />
        </aside>
      </div>

      <QuoteActionDialogs quote={quote} actions={actions} countersigner={countersigner} />
    </DetailPageFrame>
  )
}
