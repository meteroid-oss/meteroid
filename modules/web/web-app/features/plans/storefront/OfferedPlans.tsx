import {
  Badge,
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  Input,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
  cn,
} from '@md/ui'
import {
  BoxIcon,
  ChevronRightIcon,
  GripVerticalIcon,
  MoreVerticalIcon,
  PlusIcon,
} from 'lucide-react'
import { ReactNode, useState } from 'react'
import { useNavigate } from 'react-router'

import { SortableList } from '@/components/SortableList'
import { canJoinLadder, ladderOf, whyOff } from '@/features/plans/ladder/ladderOrder'
import { useSaveLadder } from '@/features/plans/ladder/useSaveLadder'
import { IconBox, ROW_HOVER, ROW_SELECTED } from '@/features/plans/storefront/parts'
import { sellsIn } from '@/features/plans/storefront/planPrice'
import { type Reading, readPrice } from '@/features/plans/storefront/priceReading'
import { usePopularMark } from '@/features/plans/storefront/usePopularMark'
import { PlanOverview, PlanStatus } from '@/rpc/api/plans/v1/models_pb'
import { PricingCard } from '@/rpc/api/pricingpage/v1/pricingpage_pb'

/** One list's frame, straight on the page (rounded as its end rows are). */
const FRAME = 'rounded-md border-[0.5px] border-foreground/13 bg-contained'

// The list holds the offered plans, then a fixed band, then the plans that could be offered.
type Item = { kind: 'plan'; plan: PlanOverview } | { kind: 'band' }
const BAND = 'band'
const keyOf = (item: Item) => (item.kind === 'band' ? BAND : item.plan.id)

interface Props {
  familyId: string
  /** Every plan of the product line: a ladder is saved whole, from the one shown. */
  plans: PlanOverview[]
  canEdit: boolean
  /** The currency and option prices show in, as the preview beside the list. */
  currency?: string
  option?: string
  /** The plan marked most popular on the pricing page. */
  popularPlanId?: string
  /** The pricing page's cards in `currency`: a plan on the page reads its price as its card. */
  cards?: PricingCard[]
  /** Marks beside a plan's name from modules, e.g. the customer portal's sign-up plan. */
  planTags?: (plan: PlanOverview) => ReactNode
  /** The plan open beside the list. */
  selectedId?: string
  onSelect: (plan: PlanOverview) => void
}

/**
 * A product line's ladder: the plans its pricing page and customer portal offer, in order, then
 * the plans it could offer, in one island. Drag a plan to reorder it, above the "Not on offer"
 * band to offer it, below to stop; click it to open its card beside the list. Every change saves
 * the whole order, refused if the ladder changed meanwhile. The plans that can't be offered, and why,
 * fold away in an island of their own.
 */
export const OfferedPlans = ({
  familyId,
  plans,
  canEdit,
  currency,
  option,
  popularPlanId,
  cards,
  planTags,
  selectedId,
  onSelect,
}: Props) => {
  const navigate = useNavigate()
  const markPopular = usePopularMark()
  const { pending, save } = useSaveLadder()
  // Where the dragged plan would land: across the band, the band says what dropping does.
  const [drop, setDrop] = useState<'offer' | 'remove'>()
  const [cantOpen, setCantOpen] = useState(false)
  const [candidateQuery, setCandidateQuery] = useState('')
  const [allCandidates, setAllCandidates] = useState(false)

  const offered = ladderOf(plans, pending[familyId])
  const offeredIds = offered.map(plan => plan.id)
  const rest = plans.filter(plan => !offeredIds.includes(plan.id))
  const candidates = rest.filter(canJoinLadder)
  const never = rest.filter(plan => !canJoinLadder(plan))
  // A line can hold hundreds of plans: list a few candidates, find the rest by name.
  const query = candidateQuery.trim().toLowerCase()
  const matching = query
    ? candidates.filter(plan => plan.name.toLowerCase().includes(query))
    : candidates
  const shownCandidates = allCandidates ? matching : matching.slice(0, CANDIDATE_LIMIT)

  const items: Item[] = [
    ...offered.map(plan => ({ kind: 'plan' as const, plan })),
    { kind: 'band' },
    ...shownCandidates.map(plan => ({ kind: 'plan' as const, plan })),
  ]
  const bandIndex = offered.length

  const reading = (plan: PlanOverview) =>
    readPrice(
      plan,
      cards?.find(card => card.planId === plan.id),
      currency,
      option
    )
  // Not priced in the preview's currency: visitors paying in it don't see the plan.
  const notIn = (plan: PlanOverview) =>
    currency && !sellsIn(plan, currency) ? currency : undefined

  const saveOrder = (order: string[], done?: string) => save(familyId, order, offeredIds, done)
  const name = (id: string) => plans.find(plan => plan.id === id)?.name
  const onReorder = (next: Item[]) => {
    const band = next.findIndex(item => item.kind === 'band')
    const order = next.slice(0, band).flatMap(item => (item.kind === 'plan' ? [item.plan.id] : []))
    const added = order.find(id => !offeredIds.includes(id))
    const removed = offeredIds.find(id => !order.includes(id))
    saveOrder(
      order,
      added
        ? `${name(added)} is now on offer`
        : removed
          ? `${name(removed)} is no longer on offer`
          : undefined
    )
  }
  const move = (id: string, by: -1 | 1) => {
    const from = offeredIds.indexOf(id)
    const to = from + by
    if (from < 0 || to < 0 || to >= offeredIds.length) return
    const order = [...offeredIds]
    ;[order[from], order[to]] = [order[to], order[from]]
    saveOrder(order)
  }

  return (
    // Straight on the page: each list is one frame, with no container around the two.
    <div className="flex flex-col gap-3">
      {/* No overflow clip: a lifted row may move past the frame; the end rows round its
          corners. The first band stays out of the list, so no plan can be dragged above it. */}
      <div className={FRAME}>
        <Band className="rounded-t-md border-b-[0.5px] border-foreground/[0.08]">On offer</Band>
        <SortableList
          items={items}
          getKey={keyOf}
          getLabel={item => (item.kind === 'plan' ? item.plan.name : 'Not on offer')}
          isFixed={item => item.kind === 'band'}
          disabled={!canEdit}
          hint="Drag a plan, or press Alt with the up or down arrow, to move it. Plans above Not on offer are on offer."
          onReorder={onReorder}
          onTargetChange={target =>
            setDrop(
              !target
                ? undefined
                : target.from < bandIndex && target.to >= bandIndex
                  ? 'remove'
                  : target.from > bandIndex && target.to <= bandIndex
                    ? 'offer'
                    : undefined
            )
          }
          className={cn(
            // Hairlines between rows, none around the list: the frame holds it. A lifted row
            // takes an opaque fill over the rows it passes.
            '[&>li+li]:border-t-[0.5px] [&>li+li]:border-foreground/[0.08] [&>li:last-child>div]:rounded-b-md [&>li:last-child]:rounded-b-md',
            '[&>li[data-state]]:bg-white dark:[&>li[data-state]]:bg-[hsl(40_3%_13%)]'
          )}
          renderItem={item =>
            item.kind === 'band' ? (
              <>
                {offered.length === 0 && (
                  <div className="flex min-h-12 items-center px-3.5 text-muted-foreground">
                    {canEdit
                      ? 'No plan on offer: drag one up, or choose Offer.'
                      : 'No plan of this line is on offer.'}
                  </div>
                )}
                <Band
                  hot={!!drop}
                  className={
                    offered.length === 0 ? 'border-t-[0.5px] border-foreground/[0.08]' : undefined
                  }
                >
                  {drop === 'remove'
                    ? 'Drop below to take it off offer'
                    : drop === 'offer'
                      ? 'Drop above to put it on offer'
                      : 'Not on offer'}
                </Band>
              </>
            ) : offeredIds.includes(item.plan.id) ? (
              <OfferedRow
                plan={item.plan}
                rank={offeredIds.indexOf(item.plan.id) + 1}
                last={offeredIds.indexOf(item.plan.id) === offeredIds.length - 1}
                price={reading(item.plan)}
                notIn={notIn(item.plan)}
                popular={item.plan.id === popularPlanId}
                tags={planTags?.(item.plan)}
                canEdit={canEdit}
                selected={item.plan.id === selectedId}
                onSelect={() => onSelect(item.plan)}
                onPopular={() => void markPopular(item.plan, item.plan.id !== popularPlanId)}
                onMove={by => move(item.plan.id, by)}
                onOpen={() => navigate(item.plan.localId)}
                onRemove={() =>
                  saveOrder(
                    offeredIds.filter(id => id !== item.plan.id),
                    `${item.plan.name} is no longer on offer`
                  )
                }
              />
            ) : (
              <CandidateRow
                plan={item.plan}
                price={reading(item.plan)}
                canEdit={canEdit}
                onOffer={() =>
                  saveOrder([...offeredIds, item.plan.id], `${item.plan.name} is now on offer`)
                }
              />
            )
          }
        />
      </div>

      {(candidates.length > CANDIDATE_LIMIT || candidateQuery !== '') && (
        <div className="flex items-center gap-3">
          <Input
            value={candidateQuery}
            onChange={event => setCandidateQuery(event.target.value)}
            placeholder="Find a plan not on offer"
            aria-label="Find a plan not on offer"
            className="h-8 max-w-xs"
          />
          <span className="text-xs text-muted-foreground">
            {shownCandidates.length} of {matching.length}
          </span>
          {matching.length > shownCandidates.length && (
            <Button variant="ghost" size="sm" onClick={() => setAllCandidates(true)}>
              Show all
            </Button>
          )}
        </div>
      )}

      {never.length > 0 && (
        <div className={FRAME}>
          <button
            type="button"
            aria-expanded={cantOpen}
            onClick={() => setCantOpen(open => !open)}
            className="flex w-full items-center gap-3 rounded-md px-3.5 py-2.5 text-left hover:bg-foreground/[0.025] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
          >
            <ChevronRightIcon
              size={14}
              className={cn(
                'shrink-0 text-muted-foreground transition-transform duration-150',
                cantOpen && 'rotate-90'
              )}
            />
            <span className="text-muted-foreground">
              {never.length === 1
                ? "1 plan can't be on offer"
                : `${never.length} plans can't be on offer`}
            </span>
          </button>
          {cantOpen &&
            never.map(plan => (
              <div
                key={plan.id}
                className="flex min-h-12 items-center gap-3 border-t-[0.5px] border-foreground/[0.08] py-2 pl-3.5 pr-2"
              >
                <IconBox>
                  <BoxIcon size={15} />
                </IconBox>
                <div className="flex min-w-0 flex-col">
                  <span className="truncate font-medium text-muted-foreground">{plan.name}</span>
                  <span className="text-xs text-muted-foreground">{whyOff(plan)}</span>
                </div>
              </div>
            ))}
        </div>
      )}
    </div>
  )
}

const CANDIDATE_LIMIT = 25

/** A fixed band of the list: "On offer", "Not on offer". `hot` while a plan is dragged across. */
const Band = ({
  hot,
  className,
  children,
}: {
  hot?: boolean
  className?: string
  children: ReactNode
}) => (
  <div
    className={cn(
      'flex h-8 items-center px-3.5 text-xs transition-colors',
      hot ? 'bg-foreground/[0.06] text-foreground' : 'bg-foreground/[0.03] text-muted-foreground',
      className
    )}
  >
    {children}
  </div>
)

/** A plan's state on the ladder: live, or the one reason customers don't see it. */
const ladderState = (plan: PlanOverview): { live: boolean; tag?: string; help: string } => {
  if (plan.planStatus === PlanStatus.DRAFT)
    return { live: false, tag: 'Draft', help: 'Goes live once published' }
  if (plan.planStatus === PlanStatus.INACTIVE)
    return { live: false, tag: 'Inactive', help: 'Hidden from customers' }
  if (plan.unlisted)
    return {
      live: false,
      tag: 'Unlisted',
      help: plan.salesLed ? 'Not on the pricing page nor in the portal' : 'In the portal only',
    }
  if (plan.salesLed)
    return { live: false, tag: 'Contact sales', help: 'On the pricing page, not in the portal' }
  return { live: true, help: 'Live on the pricing page and in the portal' }
}

/** The price, muted; what comes on top of it on hover, so the row stays one line. */
const PriceText = ({ price, className }: { price: Reading; className?: string }) =>
  price.extras.length > 0 ? (
    <Tooltip>
      <TooltipTrigger asChild>
        <span
          className={cn(
            'cursor-default whitespace-nowrap tabular-nums underline decoration-foreground/20 decoration-dotted underline-offset-[5px]',
            className
          )}
        >
          {price.headline}
        </span>
      </TooltipTrigger>
      <TooltipContent className="max-w-72 text-xs font-normal">
        {price.extras.map(extra => (
          <span key={extra} className="block">
            {extra}
          </span>
        ))}
      </TooltipContent>
    </Tooltip>
  ) : (
    <span className={cn('whitespace-nowrap tabular-nums', className)}>{price.headline}</span>
  )

/** Always there, faint until the row is hovered or lifted: where a row is picked up. */
export const Grip = () => (
  <span
    aria-hidden
    title="Drag to reorder"
    className="grid shrink-0 cursor-grab place-items-center text-faint-foreground transition-colors group-hover/row:text-muted-foreground [[data-state=dragging]_&]:text-muted-foreground"
  >
    <GripVerticalIcon size={14} />
  </span>
)

// One row per plan, 48px at least: the grip, the rank, its dot, the name and its tags, the price
// and the row's actions.
const rowBase = 'group/row relative flex min-h-12 items-center gap-3 py-2 pl-3.5 pr-2'

const OfferedRow = ({
  plan,
  rank,
  last,
  price,
  notIn,
  popular,
  tags,
  canEdit,
  selected,
  onSelect,
  onPopular,
  onMove,
  onOpen,
  onRemove,
}: {
  plan: PlanOverview
  rank: number
  last: boolean
  price: Reading
  notIn?: string
  popular: boolean
  tags?: ReactNode
  canEdit: boolean
  selected: boolean
  onSelect: () => void
  onPopular: () => void
  onMove: (by: -1 | 1) => void
  onOpen: () => void
  onRemove: () => void
}) => {
  const state = ladderState(plan)
  return (
    <div
      data-offer-row
      onClick={onSelect}
      aria-current={selected || undefined}
      className={cn(
        rowBase,
        'cursor-pointer transition-colors',
        selected ? ROW_SELECTED : ROW_HOVER
      )}
    >
      {canEdit && <Grip />}
      <span className="w-3.5 shrink-0 text-right tabular-nums text-faint-foreground">{rank}</span>
      <Tooltip>
        <TooltipTrigger asChild>
          <span
            aria-label={state.help}
            className={cn(
              'size-1.5 shrink-0 rounded-full',
              state.live ? 'bg-success' : 'border border-faint-foreground'
            )}
          />
        </TooltipTrigger>
        <TooltipContent>{state.help}</TooltipContent>
      </Tooltip>
      <span className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2 gap-y-1">
        <span className="truncate font-medium">{plan.name}</span>
        {state.tag && (
          <Badge size="sm" variant="secondary">
            {state.tag}
          </Badge>
        )}
        {tags}
        {popular && (
          <Badge size="sm" variant="info">
            Most popular
          </Badge>
        )}
        {notIn && (
          <Badge
            size="sm"
            variant="warning"
            title={`Not priced in ${notIn}: hidden for visitors paying in it`}
          >
            Not in {notIn}
          </Badge>
        )}
      </span>
      <span className="flex shrink-0 items-center gap-2.5">
        {notIn ? (
          <span className="text-muted-foreground">—</span>
        ) : (
          <PriceText price={price} className="text-muted-foreground" />
        )}
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button
              variant="ghost"
              size="icon"
              aria-label={`${plan.name} actions`}
              onClick={event => event.stopPropagation()}
              className="size-7 rounded-full text-muted-foreground hover:text-foreground data-[state=open]:bg-accent data-[state=open]:text-foreground"
            >
              <MoreVerticalIcon size={14} />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" onClick={event => event.stopPropagation()}>
            <DropdownMenuItem onSelect={onSelect}>
              {canEdit ? 'Edit the card…' : 'Open the card'}
            </DropdownMenuItem>
            {canEdit && (
              <>
                <DropdownMenuItem onSelect={onPopular}>
                  {popular ? 'Unmark most popular' : 'Mark most popular'}
                </DropdownMenuItem>
                <DropdownMenuSeparator />
                <DropdownMenuItem disabled={rank === 1} onSelect={() => onMove(-1)}>
                  Move up
                </DropdownMenuItem>
                <DropdownMenuItem disabled={last} onSelect={() => onMove(1)}>
                  Move down
                </DropdownMenuItem>
                <DropdownMenuSeparator />
                <DropdownMenuItem onSelect={onRemove}>Take off offer</DropdownMenuItem>
              </>
            )}
            <DropdownMenuItem onSelect={onOpen}>Open plan</DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </span>
    </div>
  )
}

const CandidateRow = ({
  plan,
  price,
  canEdit,
  onOffer,
}: {
  plan: PlanOverview
  price: Reading
  canEdit: boolean
  onOffer: () => void
}) => {
  const state = ladderState(plan)
  return (
    <div className={rowBase}>
      {canEdit && <Grip />}
      <span className="w-3.5 shrink-0" />
      <span className="size-1.5 shrink-0 rounded-full border border-faint-foreground" aria-hidden />
      <span className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2 gap-y-1">
        <span className="truncate font-medium text-muted-foreground">{plan.name}</span>
        <Badge size="sm" variant="secondary">
          {state.tag ?? 'Active'}
        </Badge>
      </span>
      <span className="flex shrink-0 items-center gap-2.5">
        <PriceText price={price} className="text-faint-foreground" />
        {canEdit && (
          <Button
            variant="secondary"
            size="sm"
            hasIcon
            onClick={onOffer}
            className="border-[0.5px] border-foreground/13 shadow-[0_1px_1px_rgb(0_0_0/0.04)] dark:shadow-[0_1px_1px_rgb(0_0_0/0.18)]"
          >
            <PlusIcon size={14} className="text-muted-foreground" />
            Offer
          </Button>
        )}
      </span>
    </div>
  )
}
