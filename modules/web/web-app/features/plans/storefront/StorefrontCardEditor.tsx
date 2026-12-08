import {
  Badge,
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuTrigger,
  Input,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Switch,
  cn,
} from '@md/ui'
import { keepPreviousData } from '@tanstack/react-query'
import { ArrowUpRightIcon, CheckIcon, PlusIcon, TextIcon, XIcon } from 'lucide-react'
import { useState } from 'react'
import { Link } from 'react-router'

import { SortableGrip, SortableList } from '@/components/SortableList'
import { CustomPrices } from '@/features/plans/pricingpage/CustomPrices'
import {
  CardOrder,
  PlanPricingPageForm,
  type PricingPageDraft,
  type PricingPageEditor,
} from '@/features/plans/pricingpage/PlanPricingPageForm'
import { PricingCardView } from '@/features/plans/pricingpage/PricingCardView'
import {
  MAX_HIGHLIGHTS,
  MAX_HIGHLIGHT_LENGTH,
  draftKey,
} from '@/features/plans/pricingpage/highlights'
import { PlanFacts } from '@/features/plans/storefront/PlanFacts'
import { ISLAND, IconBox, SettingRow, SettingRows } from '@/features/plans/storefront/parts'
import {
  PortalSurface,
  type PreviewTheme,
  PreviewScope,
} from '@/features/plans/storefront/previewTheme'
import { useDebounceValue } from '@/hooks/useDebounce'
import { useQuery } from '@/lib/connectrpc'
import { PlanOverview } from '@/rpc/api/plans/v1/models_pb'
import { getPricingPage } from '@/rpc/api/pricingpage/v1/pricingpage-PricingPageService_connectquery'

/**
 * A plan of the ladder, open beside it: its figures, its pricing page card as the server renders
 * the unsaved copy (in the customer's colours), and the copy's settings in rows. Saving or
 * closing goes back to the preview.
 */
export const StorefrontCardEditor = ({
  familyId,
  plan,
  currency,
  option,
  tenantCurrencies,
  reportingCurrency,
  canEdit,
  theme,
  onClose,
}: {
  familyId: string
  plan: PlanOverview
  currency?: string
  option?: string
  tenantCurrencies: string[]
  reportingCurrency?: string
  canEdit: boolean
  theme: PreviewTheme
  onClose: () => void
}) => {
  const [draft, setDraft] = useState<PricingPageDraft>()
  // The card re-renders a moment after typing stops, not on every key.
  const debounced = useDebounceValue(draft ? JSON.stringify(draft) : '', 200)
  const page = useQuery(
    getPricingPage,
    {
      productFamilyId: familyId,
      currency,
      option,
      draft: debounced ? (JSON.parse(debounced) as PricingPageDraft) : undefined,
    },
    { placeholderData: keepPreviousData }
  ).data?.page
  const card = page?.cards.find(c => c.planId === plan.id)
  const unlisted = draft?.unlisted ?? plan.unlisted

  return (
    <div className="mt-unfold flex flex-col gap-4">
      <div className="flex min-h-7 items-center gap-2">
        <h2 className="min-w-0 truncate text-[15px] font-medium leading-6">{plan.name}</h2>
        {plan.hasDraftVersion && plan.activeVersion && (
          <Badge size="sm" variant="secondary">
            Draft v{plan.activeVersion.version + 1} open
          </Badge>
        )}
        <span className="flex-1" />
        <Button variant="ghost" size="sm" hasIcon asChild>
          <Link to={plan.localId}>
            <ArrowUpRightIcon size={14} className="text-muted-foreground" />
            Open plan
          </Link>
        </Button>
        <Button
          variant="ghost"
          size="icon"
          className="size-7 text-muted-foreground"
          aria-label="Close"
          onClick={onClose}
        >
          <XIcon size={15} />
        </Button>
      </div>

      <PlanFacts
        plan={plan}
        currency={currency}
        tenantCurrencies={tenantCurrencies}
        reportingCurrency={reportingCurrency}
      />

      <span className="mt-2 text-xs text-muted-foreground">Pricing page card</span>
      <div className="mx-auto w-full max-w-[300px]">
        {card && page ? (
          <PreviewScope theme={theme}>
            <PortalSurface>
              <PricingCardView
                card={card}
                currency={page.currency}
                option={page.option}
                size="sm"
              />
            </PortalSurface>
          </PreviewScope>
        ) : unlisted ? (
          <p className="rounded-lg border-[0.5px] border-dashed border-foreground/13 px-4 py-8 text-center text-muted-foreground">
            Hidden from pricing pages
          </p>
        ) : (
          <p className="rounded-lg border-[0.5px] border-dashed border-foreground/13 px-4 py-8 text-center text-muted-foreground">
            Not on the pricing page yet: it shows once the plan is published, on offer and sold in{' '}
            {page?.currency ?? 'this currency'}.
          </p>
        )}
      </div>

      <PlanPricingPageForm
        planId={plan.id}
        planVersionId={plan.activeVersion?.id}
        readOnly={!canEdit}
        onCancel={onClose}
        onSaved={onClose}
        onDraftChange={setDraft}
        renderFields={editor => <CardFields editor={editor} plan={plan} onCancel={onClose} />}
      />
    </div>
  )
}

/** The card's copy as settings in rows, its highlights in an island, Cancel and Save. */
const CardFields = ({
  editor,
  plan,
  onCancel,
}: {
  editor: PricingPageEditor
  plan: PlanOverview
  onCancel: () => void
}) => {
  const {
    readOnly,
    charges,
    draft,
    set,
    setHighlights,
    features,
    available,
    availableGroups,
    full,
    dirty,
    choosable,
    previewCard,
    previewPage,
    optionChoices,
    popularElsewhere,
    featuresLoaded,
    canPickFeatures,
    saving,
  } = editor
  const trialDays = plan.trial?.terms?.durationDays
  const defaultButton = draft.salesLed
    ? 'Contact sales'
    : trialDays
      ? `Start a ${trialDays}-day trial`
      : 'Get started'

  return (
    <div className="flex flex-col gap-4">
      <SettingRows>
        <SettingRow
          title="How it's sold"
          detail={
            draft.salesLed
              ? 'Visitors contact your team. Not offered in the portal.'
              : 'Customers sign up and upgrade to it themselves.'
          }
          wide
          control={
            <Select
              value={draft.salesLed ? 'sales' : 'self-serve'}
              disabled={readOnly}
              onValueChange={value => set('salesLed', value === 'sales')}
            >
              <SelectTrigger aria-label="How it's sold">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="self-serve">Self-serve</SelectItem>
                <SelectItem value="sales">Contact sales</SelectItem>
              </SelectContent>
            </Select>
          }
        />
        {draft.salesLed && (
          <>
            <SettingRow
              title="Contact link"
              detail="Where the button takes visitors."
              wide
              control={
                <Input
                  type="url"
                  aria-label="Contact link"
                  value={draft.contactUrl}
                  disabled={readOnly}
                  placeholder="https://example.com/contact"
                  onChange={e => set('contactUrl', e.target.value)}
                />
              }
            />
            <SettingRow
              title="Price"
              detail={
                draft.showPrice ? 'Shown on the card.' : 'Hidden: the card reads "Custom pricing".'
              }
              control={
                <Switch
                  aria-label="Show the price"
                  checked={draft.showPrice}
                  disabled={readOnly}
                  onCheckedChange={checked => set('showPrice', checked)}
                />
              }
            />
          </>
        )}
        <SettingRow
          title="Tagline"
          detail="One line under the name."
          wide
          control={
            <Input
              aria-label="Tagline"
              value={draft.tagline}
              disabled={readOnly}
              placeholder="For growing teams"
              onChange={e => set('tagline', e.target.value)}
            />
          }
        />
        <SettingRow
          title="Button"
          detail={<>Empty: &ldquo;{defaultButton}&rdquo;.</>}
          wide
          control={
            <Input
              aria-label="Button label"
              value={draft.ctaLabel}
              disabled={readOnly}
              placeholder={defaultButton}
              onChange={e => set('ctaLabel', e.target.value)}
            />
          }
        />
        <SettingRow
          title="Most popular"
          detail={
            popularElsewhere && !draft.popular
              ? `${popularElsewhere} has it now: this moves it.`
              : 'One plan per line: this unmarks the others.'
          }
          control={
            <Switch
              aria-label="Most popular"
              checked={draft.popular}
              disabled={readOnly}
              onCheckedChange={checked => set('popular', checked)}
            />
          }
        />
        <SettingRow
          title="Hidden from pricing pages"
          control={
            <Switch
              aria-label="Hidden from pricing pages"
              checked={draft.unlisted}
              disabled={readOnly}
              onCheckedChange={checked => set('unlisted', checked)}
            />
          }
        />
      </SettingRows>

      {choosable && !(draft.salesLed && !draft.showPrice) && (
        <CardOrder
          charges={charges}
          card={previewCard}
          currency={previewPage?.currency}
          productOrder={draft.productOrder}
          hiddenProductIds={draft.hiddenProductIds}
          readOnly={readOnly}
          onOrder={order => set('productOrder', order)}
          onShown={(productIds, shown) =>
            set(
              'hiddenProductIds',
              shown
                ? draft.hiddenProductIds.filter(id => !productIds.includes(id))
                : [...draft.hiddenProductIds, ...productIds]
            )
          }
        />
      )}

      {previewPage && (
        <CustomPrices
          value={draft.customPrices}
          onChange={next => set('customPrices', next)}
          options={optionChoices}
          currencies={previewPage.currencies}
          readOnly={readOnly}
        />
      )}

      <div className="flex flex-col gap-2">
        <div className="flex items-baseline justify-between gap-2">
          <span className="text-xs text-muted-foreground">Highlights</span>
          <span className="text-xs tabular-nums text-faint-foreground">
            {draft.highlights.length} / {MAX_HIGHLIGHTS}
          </span>
        </div>
        {draft.highlights.length > 0 && (
          // An island of rows: drag a line by its grip, or Alt with an arrow.
          <SortableList
            items={draft.highlights}
            getKey={highlight => highlight.key}
            getLabel={highlight =>
              highlight.kind === 'feature'
                ? (features.get(highlight.featureId)?.name ?? 'Feature')
                : highlight.text || 'Highlight'
            }
            handle
            disabled={readOnly}
            onReorder={next => setHighlights(() => next)}
            className={cn(
              ISLAND,
              '[&>li+li]:border-t-[0.5px] [&>li+li]:border-foreground/[0.08]',
              '[&>li[data-state]]:bg-white dark:[&>li[data-state]]:bg-[hsl(40_3%_13%)]'
            )}
            renderItem={highlight => {
              const feature =
                highlight.kind === 'feature' ? features.get(highlight.featureId) : undefined
              return (
                <div className="group/row relative flex min-h-12 items-center gap-3 py-2 pl-3.5 pr-2">
                  {!readOnly && <SortableGrip handle />}
                  <IconBox>
                    {highlight.kind === 'feature' ? (
                      <CheckIcon size={15} />
                    ) : (
                      <TextIcon size={15} />
                    )}
                  </IconBox>
                  {highlight.kind === 'feature' ? (
                    <div className="flex h-8 min-w-0 flex-1 items-center gap-2 rounded-md border border-field-border bg-field px-2.5">
                      <span className="truncate">{feature?.name ?? 'Feature'}</span>
                      <span className="truncate text-xs text-muted-foreground">
                        {feature ? feature.value : featuresLoaded ? 'Not granted by this plan' : ''}
                      </span>
                    </div>
                  ) : (
                    <Input
                      aria-label="Highlight"
                      className="min-w-0 flex-1"
                      value={highlight.text}
                      maxLength={MAX_HIGHLIGHT_LENGTH}
                      disabled={readOnly}
                      placeholder="Priority support"
                      onChange={e =>
                        setHighlights(list =>
                          list.map(h =>
                            h.key === highlight.key ? { ...h, text: e.target.value } : h
                          )
                        )
                      }
                    />
                  )}
                  <span className="w-[52px] shrink-0 text-xs text-faint-foreground">
                    {highlight.kind === 'feature' ? 'Feature' : 'Line'}
                  </span>
                  {!readOnly && (
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon"
                      className="size-7 shrink-0 rounded-full text-muted-foreground"
                      aria-label="Remove"
                      onClick={() =>
                        setHighlights(list => list.filter(h => h.key !== highlight.key))
                      }
                    >
                      <XIcon size={14} />
                    </Button>
                  )}
                </div>
              )
            }}
          />
        )}
        {!readOnly && (
          <div className="-ml-2 flex flex-wrap items-center gap-0.5">
            {canPickFeatures && (
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    hasIcon
                    disabled={full || available.length === 0}
                    className={QUIET}
                  >
                    <PlusIcon size={14} /> Feature
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="start" className="max-h-72 overflow-y-auto">
                  {availableGroups.map(group => (
                    <DropdownMenuGroup key={group.key}>
                      <DropdownMenuLabel className="text-xs font-normal text-muted-foreground">
                        {group.name}
                      </DropdownMenuLabel>
                      {group.items.map(feature => (
                        <DropdownMenuItem
                          key={feature.id}
                          onSelect={() =>
                            setHighlights(list => [
                              ...list,
                              { key: draftKey(), kind: 'feature', featureId: feature.id },
                            ])
                          }
                        >
                          <span className="truncate">{feature.name}</span>
                          <span className="ml-auto pl-4 text-xs text-muted-foreground">
                            {feature.value}
                          </span>
                        </DropdownMenuItem>
                      ))}
                    </DropdownMenuGroup>
                  ))}
                </DropdownMenuContent>
              </DropdownMenu>
            )}
            <Button
              type="button"
              variant="ghost"
              size="sm"
              hasIcon
              disabled={full}
              className={QUIET}
              onClick={() =>
                setHighlights(list => [...list, { key: draftKey(), kind: 'text', text: '' }])
              }
            >
              <PlusIcon size={14} /> Line of text
            </Button>
          </div>
        )}
      </div>

      {!readOnly && (
        <div className="flex justify-end gap-2 border-t-[0.5px] border-foreground/[0.08] pt-3">
          <Button type="button" variant="secondary" size="sm" onClick={onCancel}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" size="sm" disabled={!dirty || saving}>
            Save
          </Button>
        </div>
      )}
    </div>
  )
}

// The quiet add: muted text, no fill until hovered.
const QUIET = 'font-normal text-muted-foreground hover:bg-transparent hover:text-foreground'
