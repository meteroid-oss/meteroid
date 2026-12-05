import { skipToken } from '@connectrpc/connect-query'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Skeleton,
  Tabs,
  TabsList,
  TabsTrigger,
  cn,
} from '@md/ui'
import { keepPreviousData } from '@tanstack/react-query'
import { LockIcon } from 'lucide-react'
import { ReactNode, useState } from 'react'

import { DetailPageSurface } from '@/components/layouts/DetailLayout'
import { Slot, slotItems } from '@/edition'
import { ladderOf } from '@/features/plans/ladder/ladderOrder'
import { OptionSwitch } from '@/features/plans/pricingpage/OptionSwitch'
import { PricingPagePreview } from '@/features/plans/pricingpage/PricingPagePreview'
import { OfferedPlans } from '@/features/plans/storefront/OfferedPlans'
import { PageSwitches } from '@/features/plans/storefront/PageSwitches'
import {
  PreviewBrandingBar,
  PreviewThemeControls,
  usePreviewBranding,
} from '@/features/plans/storefront/PreviewBranding'
import { StorefrontCardEditor } from '@/features/plans/storefront/StorefrontCardEditor'
import { SectionHeading } from '@/features/plans/storefront/parts'
import { sellsIn } from '@/features/plans/storefront/planPrice'
import { SEGMENT, SEGMENTED } from '@/features/pricing/lines/editorStyles'
import { useCurrency } from '@/hooks/useCurrency'
import { useQuery } from '@/lib/connectrpc'
import { PlanOverview, PlanStatus } from '@/rpc/api/plans/v1/models_pb'
import { getPricingPage } from '@/rpc/api/pricingpage/v1/pricingpage-PricingPageService_connectquery'
import { listTenantCurrencies } from '@/rpc/api/tenants/v1/tenants-TenantsService_connectquery'

import type { StorefrontContext } from '@/edition/types'

interface Props {
  familyId: string
  familyLocalId: string
  familyName: string
  /** Every plan of the product line. */
  plans: PlanOverview[]
  isLoading: boolean
  canEdit: boolean
  /** Unset: the pricing page's default. */
  currency?: string
  option?: string
  onCurrency: (currency: string) => void
  onOption: (alias: string) => void
  /** Under the preview, e.g. the quote templates line. */
  footer?: ReactNode
}

type PreviewTab = 'page' | 'portal'

/** The plans a customer can be on in the portal, in the ladder's order: live and self-serve. */
const portalPlans = (plans: PlanOverview[], currency?: string) =>
  ladderOf(plans).filter(
    plan =>
      plan.planStatus === PlanStatus.ACTIVE &&
      !plan.salesLed &&
      (!currency || sellsIn(plan, currency))
  )

/**
 * What a product line offers its customers: the plans on its pricing page and in its customer
 * portal, in order, how customers sign up and what they may do there, beside a preview of the pricing page
 * (or the portal) in the customer's colours. A card opens for editing in the preview's place.
 */
export const StorefrontView = ({
  familyId,
  familyLocalId,
  familyName,
  plans,
  isLoading,
  canEdit,
  currency,
  option,
  onCurrency,
  onOption,
  footer,
}: Props) => {
  const reportingCurrency = useCurrency().currency
  const tenantCurrencies = useQuery(listTenantCurrencies).data?.currencies ?? []
  const page = useQuery(
    getPricingPage,
    familyId ? { productFamilyId: familyId, currency, option } : skipToken,
    { placeholderData: keepPreviousData }
  ).data?.page
  const [tab, setTab] = useState<PreviewTab>('page')
  const [editingId, setEditingId] = useState<string>()
  const branding = usePreviewBranding()
  const theme = branding.theme
  const [customerPick, setCustomerPick] = useState<string>()
  const editing = plans.find(plan => plan.id === editingId)

  const shownCurrency = page?.currency || currency
  const inPortal = portalPlans(plans, shownCurrency)
  // A customer on the second plan by default: one plan to upgrade to, one to downgrade to.
  const customer =
    inPortal.find(plan => plan.id === customerPick) ?? inPortal[Math.min(1, inPortal.length - 1)]

  const context: StorefrontContext = {
    familyId,
    familyLocalId,
    familyName,
    plans,
    canEdit,
    currency: shownCurrency,
    previewTheme: theme,
    customerPlanId: customer?.id,
  }
  // The customer portal module adds how customers sign up, each plan's portal policy, and the
  // portal preview.
  const Sections = slotItems('storefront.sections')[0]
  const PortalPreview = slotItems('storefront.portalPreview')[0]

  return (
    <DetailPageSurface>
      <div className="grid flex-1 lg:grid-cols-2">
        <div className="px-4 pb-12 pt-8 sm:px-[max(16px,3vw)]">
          <div className="mx-auto flex max-w-[720px] flex-col text-[13px]">
            <StorefrontSection
              title="Plans on offer"
              hint="The order on the page and in the portal: customers upgrade down the list."
            >
              {isLoading ? (
                <Skeleton className="h-56 w-full rounded-lg" />
              ) : (
                <OfferedPlans
                  familyId={familyId}
                  plans={plans}
                  canEdit={canEdit}
                  currency={shownCurrency}
                  option={page?.option ?? option}
                  popularPlanId={page?.cards.find(card => card.popular)?.planId}
                  cards={page?.cards}
                  planTags={plan => (
                    <Slot name="storefront.planTags" familyId={familyId} plan={plan} />
                  )}
                  selectedId={editingId}
                  onSelect={plan => setEditingId(plan.id)}
                />
              )}
            </StorefrontSection>
            <StorefrontSection title="Pricing page switches">
              {isLoading ? (
                <Skeleton className="h-28 w-full rounded-lg" />
              ) : (
                <PageSwitches familyId={familyId} plans={plans} canEdit={canEdit} />
              )}
            </StorefrontSection>
            {Sections ? (
              <Sections {...context} />
            ) : (
              <>
                <StorefrontSection divided title="New customers" locked />
                <StorefrontSection divided title="In the portal" locked />
              </>
            )}
          </div>
        </div>

        {/* Between the app's base and the surface: where the customer's view is shown. */}
        <div className="border-t-[0.5px] border-foreground/13 bg-[hsl(240_4.8%_97.6%)] dark:bg-[hsl(40_3.5%_8%)] lg:border-l-[0.5px] lg:border-t-0">
          {/* Stays in view while the settings beside it scroll. */}
          <aside
            aria-label={editing ? 'Card' : 'Preview'}
            className="flex flex-col gap-4 px-4 pb-10 pt-6 text-[13px] sm:px-10 lg:sticky lg:top-[var(--env-banner-height,0px)] lg:max-h-[calc(100svh-var(--env-banner-height,0px))] lg:overflow-y-auto"
          >
            {editing ? (
              <StorefrontCardEditor
                key={editing.id}
                familyId={familyId}
                plan={editing}
                currency={shownCurrency}
                option={page?.option ?? option}
                tenantCurrencies={tenantCurrencies}
                reportingCurrency={reportingCurrency}
                canEdit={canEdit}
                theme={theme}
                onClose={() => setEditingId(undefined)}
              />
            ) : (
              <>
                {/* What is previewed on the left, how and for whom on the right. */}
                <div className="flex min-w-0 flex-wrap items-center gap-1.5">
                  <Tabs value={tab} onValueChange={value => setTab(value as PreviewTab)}>
                    <TabsList aria-label="Preview" className={SEGMENTED}>
                      <TabsTrigger value="page" className={SEGMENT}>
                        Pricing page
                      </TabsTrigger>
                      <TabsTrigger value="portal" className={SEGMENT}>
                        Portal
                      </TabsTrigger>
                    </TabsList>
                  </Tabs>
                  <span className="min-w-0 flex-1" />
                  <PreviewThemeControls branding={branding} />
                  {tab === 'page' ? (
                    <>
                      {page && page.options.length > 1 && (
                        <OptionSwitch
                          familyId={familyId}
                          currency={page.currency}
                          options={page.options}
                          value={page.option}
                          onChange={onOption}
                          size="sm"
                          variant="select"
                        />
                      )}
                      {page && page.currencies.length > 0 && (
                        <Select
                          value={page.currency}
                          onValueChange={onCurrency}
                          disabled={page.currencies.length < 2}
                        >
                          <SelectTrigger
                            aria-label="Currency"
                            className="h-7 w-[76px] shrink-0 px-2.5 text-xs"
                          >
                            <SelectValue />
                          </SelectTrigger>
                          <SelectContent align="end">
                            {page.currencies.map(code => (
                              <SelectItem key={code} value={code}>
                                {code}
                              </SelectItem>
                            ))}
                          </SelectContent>
                        </Select>
                      )}
                    </>
                  ) : (
                    PortalPreview &&
                    inPortal.length > 0 && (
                      <Select value={customer?.id} onValueChange={setCustomerPick}>
                        <SelectTrigger
                          aria-label="Preview as a customer on"
                          title="Preview as a customer on"
                          className="h-7 w-auto min-w-0 max-w-[160px] shrink-0 px-2.5 text-xs"
                        >
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent align="end">
                          {inPortal.map(plan => (
                            <SelectItem key={plan.id} value={plan.id}>
                              On {plan.name}
                            </SelectItem>
                          ))}
                        </SelectContent>
                      </Select>
                    )
                  )}
                </div>
                <PreviewBrandingBar branding={branding} />
                {tab === 'page' ? (
                  <PricingPagePreview
                    variant="panel"
                    familyId={familyId}
                    plans={plans}
                    canEdit={canEdit}
                    currency={currency}
                    option={option}
                    onCurrency={onCurrency}
                    onOption={onOption}
                    onEditCard={setEditingId}
                    theme={theme}
                    footer={footer}
                  />
                ) : PortalPreview ? (
                  <PortalPreview {...context} />
                ) : (
                  <AvailableWithPortal />
                )}
              </>
            )}
          </aside>
        </div>
      </div>
    </DetailPageSurface>
  )
}

/** "Available with the customer portal": a section or preview its module would fill. */
export const AvailableWithPortal = () => (
  <span className="inline-flex h-6 w-fit items-center gap-1.5 rounded-full border-[0.5px] border-border bg-accent px-2.5 text-xs text-foreground">
    <LockIcon size={11} className="text-muted-foreground" aria-hidden />
    Available with the customer portal
  </span>
)

/**
 * A section of the Storefront's settings: a 15px heading (and at most a faint hint on its right),
 * 28px above and below, a hairline between two. `locked`: its module isn't there (or not
 * entitled), so the heading and "Available with the customer portal" stand in for it.
 */
export const StorefrontSection = ({
  title,
  hint,
  locked,
  divided,
  children,
}: {
  title: string
  hint?: ReactNode
  locked?: boolean
  /** A hairline above it even when no section is right before it (a module's first section). */
  divided?: boolean
  children?: ReactNode
}) => (
  <section
    className={cn(
      'py-7 [&+&]:border-t-[0.5px] [&+&]:border-foreground/13',
      divided ? 'border-t-[0.5px] border-foreground/13' : 'first:pt-0'
    )}
  >
    <SectionHeading title={title} hint={hint} />
    {locked && <AvailableWithPortal />}
    {children}
  </section>
)
