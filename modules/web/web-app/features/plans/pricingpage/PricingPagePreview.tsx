import { Button, Skeleton, cn } from '@md/ui'
import { keepPreviousData } from '@tanstack/react-query'
import { PencilIcon } from 'lucide-react'
import { CSSProperties, ReactNode, useState } from 'react'

import { PanelEmptyState } from '@/components/empty-state/PanelEmptyState'
import { ToolbarSelect } from '@/components/layouts'
import { OptionSwitch } from '@/features/plans/pricingpage/OptionSwitch'
import { PlanPricingPageSheet } from '@/features/plans/pricingpage/PlanPricingPageSheet'
import { PricingCardView } from '@/features/plans/pricingpage/PricingCardView'
import {
  PortalSurface,
  type PreviewTheme,
  PreviewScope,
} from '@/features/plans/storefront/previewTheme'
import { useQuery } from '@/lib/connectrpc'
import { rpcErrorMessage } from '@/lib/rpcError'
import { PlanOverview } from '@/rpc/api/plans/v1/models_pb'
import { getPricingPage } from '@/rpc/api/pricingpage/v1/pricingpage-PricingPageService_connectquery'

interface Props {
  familyId: string
  /** The product line's plans, to edit a card against its published version. */
  plans: PlanOverview[]
  canEdit: boolean
  /** Unset: the page's default. */
  currency?: string
  option?: string
  onCurrency: (currency: string) => void
  onOption: (alias: string) => void
  /** Before the page's controls in the card toolbar, e.g. the product line picker. */
  controls?: ReactNode
  /** Under the cards, e.g. the quote templates line the other views have in their footer. */
  footer?: ReactNode
  /** `panel`: in a column beside other content (Storefront), which holds the page's controls:
   * only the cards, wrapping onto more rows when the column is narrow. */
  variant?: 'page' | 'panel'
  /** The customer's colours the cards show in (the portal theme): the accent colours the popular
   * card. Unset: the app's own. */
  theme?: PreviewTheme
  /** Opens a card's copy for editing where the caller shows it (the Storefront's editor), in
   * place of the sheet: the whole card is the button. */
  onEditCard?: (planId: string) => void
  /** The plan whose card is open elsewhere, outlined. */
  selectedPlanId?: string
}

interface Editing {
  planId: string
  planName: string
  planVersionId?: string
}

/** A product line's public pricing page as a visitor paying in a currency sees it. Its order is
 * the ladder's. */
export const PricingPagePreview = ({
  familyId,
  plans,
  canEdit,
  currency,
  option,
  onCurrency,
  onOption,
  controls,
  footer,
  variant = 'page',
  theme,
  onEditCard,
  selectedPlanId,
}: Props) => {
  const panel = variant === 'panel'
  const [editing, setEditing] = useState<Editing>()

  const query = useQuery(
    getPricingPage,
    { productFamilyId: familyId, currency, option },
    { placeholderData: keepPreviousData }
  )
  const page = query.data?.page

  const edit = (planId: string, planName: string) => {
    const plan = plans.find(p => p.id === planId)
    setEditing({ planId, planName, planVersionId: plan?.activeVersion?.id })
  }

  const notSold =
    page && page.notSoldPlanNames.length > 0 ? (
      <span className="text-xs text-faint-foreground">
        {page.notSoldPlanNames.join(', ')} not shown: not priced in {page.currency}.
      </span>
    ) : undefined
  // In the customer's colours when a theme is given; text around the cards stays the app's.
  const themed = (cards: ReactNode) =>
    theme ? (
      <PreviewScope theme={theme}>
        <PortalSurface>{cards}</PortalSurface>
      </PreviewScope>
    ) : (
      cards
    )

  return (
    // Deliberately without the list card: a preview of the public page reads as that page, on
    // the window's own background, its controls centred above it as a pricing page's toggle is.
    <div className={cn('flex flex-col', !panel && 'min-h-0 flex-1')}>
      {!panel && (
        <div className="flex min-h-11 shrink-0 flex-wrap items-center justify-center gap-1 px-3 py-[7px]">
          <div className="contents">
            {controls}
            {page && page.currencies.length > 0 && (
              <ToolbarSelect
                label="As seen paying in"
                value={page.currency}
                options={page.currencies.map(code => ({ value: code, label: code }))}
                onChange={onCurrency}
                disabled={page.currencies.length < 2}
              />
            )}
            {page && page.options.length > 1 && (
              <OptionSwitch
                familyId={familyId}
                currency={page.currency}
                options={page.options}
                value={page.option}
                onChange={onOption}
                size="sm"
                variant="switch"
              />
            )}
          </div>
        </div>
      )}
      {/* The cards keep the public page's own accent (on purpose). */}
      <div className={cn(!panel && 'min-h-0 flex-1 overflow-y-auto')}>
        <div className={cn(!panel && 'px-3 pb-8 pt-3')}>
          {query.isLoading ? (
            <CardsSkeleton />
          ) : !page ? (
            <PanelEmptyState
              tone="destructive"
              title="The pricing page could not be loaded"
              description={rpcErrorMessage(query.error, 'Try again in a moment.')}
              action={
                <Button variant="secondary" size="sm" onClick={() => query.refetch()}>
                  Retry
                </Button>
              }
            />
          ) : page.cards.length === 0 ? (
            <PanelEmptyState
              title="No plan of this line is on the pricing page"
              description="Put one on the ladder to show it here."
            />
          ) : (
            themed(
              <div
                style={{ '--cards': page.cards.length } as CSSProperties}
                className={cn(
                  'grid transition-opacity',
                  panel
                    ? 'grid-cols-[repeat(auto-fit,minmax(min(100%,210px),1fr))] gap-3'
                    : 'grid-cols-1 gap-4 sm:grid-cols-2 lg:[grid-template-columns:repeat(var(--cards),minmax(0,1fr))]',
                  query.isPlaceholderData && query.isFetching && 'opacity-60'
                )}
              >
                {page.cards.map(card =>
                  canEdit && onEditCard ? (
                    // The whole card opens its copy; "Edit" shows on hover and focus.
                    <div
                      key={card.planId}
                      role="button"
                      tabIndex={0}
                      aria-label={`Edit the ${card.planName} card`}
                      onClick={event => {
                        // The usage-levels slider is the card's own control, not a way in.
                        if ((event.target as HTMLElement).closest('[role="slider"]')) return
                        onEditCard(card.planId)
                      }}
                      onKeyDown={event => {
                        if (event.key === 'Enter' || event.key === ' ') {
                          event.preventDefault()
                          onEditCard(card.planId)
                        }
                      }}
                      className={cn(
                        'group/card relative cursor-pointer rounded-[var(--mtp-r-card,10px)] text-left outline-none transition-transform duration-200 ease-out hover:-translate-y-px focus-visible:ring-2 focus-visible:ring-ring motion-reduce:transition-none',
                        selectedPlanId === card.planId && 'ring-[3px] ring-brand/25'
                      )}
                    >
                      <span
                        aria-hidden
                        className="pointer-events-none absolute right-2.5 top-2.5 z-[1] grid size-7 place-items-center rounded-full bg-accent text-muted-foreground opacity-0 transition-opacity duration-150 group-hover/card:opacity-100 group-focus-visible/card:opacity-100"
                      >
                        <PencilIcon size={13} />
                      </span>
                      <PricingCardView
                        card={card}
                        currency={page.currency}
                        option={page.option}
                        size={panel ? 'sm' : 'md'}
                      />
                    </div>
                  ) : (
                    <PricingCardView
                      key={card.planId}
                      card={card}
                      currency={page.currency}
                      option={page.option}
                      size={panel ? 'sm' : 'md'}
                      footer={
                        canEdit && (
                          <Button
                            variant="secondary"
                            size="sm"
                            className="mt-0 h-7 px-2.5 text-xs"
                            onClick={() => edit(card.planId, card.planName)}
                          >
                            Edit copy
                          </Button>
                        )
                      }
                    />
                  )
                )}
              </div>
            )
          )}
          {(notSold || footer) && (
            <div className={cn('flex flex-col', panel ? 'mt-3 gap-2' : 'mt-4 gap-1')}>
              {notSold}
              {footer}
            </div>
          )}
        </div>
      </div>

      {editing && (
        <PlanPricingPageSheet
          planId={editing.planId}
          planName={editing.planName}
          planVersionId={editing.planVersionId}
          onClose={() => setEditing(undefined)}
        />
      )}
    </div>
  )
}

const CardsSkeleton = () => (
  <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
    {[0, 1, 2, 3].map(i => (
      <Skeleton key={i} className="h-96 w-full rounded-lg" />
    ))}
  </div>
)
