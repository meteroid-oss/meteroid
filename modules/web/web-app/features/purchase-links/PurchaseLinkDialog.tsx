import { useMutation } from '@connectrpc/connect-query'
import {
  Button,
  Form,
  InputFormField,
  SelectFormField,
  SelectGroup,
  SelectItem,
  SelectLabel,
  SidePanel,
  SidePanelBody,
  SidePanelCancel,
  SidePanelFooter,
  SidePanelHeader,
  SidePanelSection,
  SwitchFormField,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { useMemo } from 'react'
import { useWatch } from 'react-hook-form'
import { toast } from 'sonner'
import { z } from 'zod'

import { AdvancedSection, useHasFieldErrors } from '@/components/form'
import { useGrantNames } from '@/features/offers/GrantChips'
import { grantsFromProto } from '@/features/offers/grants'
import { offerSummary } from '@/features/offers/offers'
import { couponGivesLabel } from '@/features/productCatalog/coupons/discountLabel'
import {
  APPLIED_NONE,
  appliedFields,
  appliedValue,
  couponValue,
  offerValue,
} from '@/features/purchase-links/appliedAtPurchase'
import { invalidatePurchaseLinks } from '@/features/purchase-links/utils'
import { entitlementCodes, useGate } from '@/hooks/useEntitlement'
import { useZodForm } from '@/hooks/useZodForm'
import { useQuery } from '@/lib/connectrpc'
import { listCoupons } from '@/rpc/api/coupons/v1/coupons-CouponsService_connectquery'
import { ListCouponRequest_CouponFilter } from '@/rpc/api/coupons/v1/coupons_pb'
import { listOffers } from '@/rpc/api/offers/v1/offers-OffersService_connectquery'
import {
  createPurchaseLink,
  updatePurchaseLink,
} from '@/rpc/api/purchaselinks/v1/purchaselinks-PurchaseLinksService_connectquery'
import {
  AllowedBuyerTypes,
  PurchaseLink,
  TaxIdCollection,
} from '@/rpc/api/purchaselinks/v1/purchaselinks_pb'

import type { OptionLike } from '@/features/plans/currencies/priceCells'

const isHttpUrl = (value: string) => {
  try {
    const url = new URL(value)
    return url.protocol === 'https:' || url.protocol === 'http:'
  } catch {
    return false
  }
}

const redirectUrl = z
  .string()
  .trim()
  .max(2048)
  .refine(v => v === '' || isHttpUrl(v), 'Enter an absolute http(s) URL')

const buyerTypeKeys = ['ALL', 'COMPANIES_ONLY', 'INDIVIDUALS_ONLY'] as const

const buyerTypeLabels = {
  ALL: 'Companies and individuals',
  COMPANIES_ONLY: 'Companies only',
  INDIVIDUALS_ONLY: 'Individuals only',
} satisfies Record<keyof typeof AllowedBuyerTypes, string>

const taxIdKeys = ['OFF', 'OPTIONAL', 'REQUIRED'] as const

const taxIdLabels = {
  OFF: 'Not asked',
  OPTIONAL: 'Optional',
  REQUIRED: 'Required',
} satisfies Record<keyof typeof TaxIdCollection, string>

// Select items can't carry an empty value.
const DEFAULT_OPTION = '__default__'

const schema = z.object({
  option: z.string(),
  name: z.string().trim().min(1, 'Name is required').max(200),
  allowCouponCodes: z.boolean(),
  applied: z.string(),
  listed: z.boolean(),
  successUrl: redirectUrl,
  cancelUrl: redirectUrl,
  allowedBuyerTypes: z.enum(buyerTypeKeys),
  requireBillingAddress: z.boolean(),
  taxIdCollection: z.enum(taxIdKeys),
})

export const PurchaseLinkDialog = ({
  planId,
  link,
  options,
  showListed,
  planIssuesLicense,
  onCreated,
  onClose,
}: {
  planId: string
  link?: PurchaseLink
  /** The options the plan's active version sells. */
  options: OptionLike[]
  showListed: boolean
  planIssuesLicense: boolean
  onCreated: (link: PurchaseLink) => void
  onClose: () => void
}) => {
  const queryClient = useQueryClient()
  const methods = useZodForm({
    schema,
    defaultValues: {
      option: link?.option ?? DEFAULT_OPTION,
      name: link?.name ?? '',
      allowCouponCodes: link?.allowCouponCodes ?? false,
      applied: appliedValue(link),
      listed: link?.listed ?? false,
      successUrl: link?.successUrl ?? '',
      cancelUrl: link?.cancelUrl ?? '',
      allowedBuyerTypes:
        buyerTypeKeys.find(key => AllowedBuyerTypes[key] === link?.allowedBuyerTypes) ?? 'ALL',
      requireBillingAddress: link?.requireBillingAddress ?? true,
      taxIdCollection:
        taxIdKeys.find(key => TaxIdCollection[key] === link?.taxIdCollection) ?? 'OPTIONAL',
    },
  })

  const listed = useWatch({ control: methods.control, name: 'listed' })
  const allowedBuyerTypes = useWatch({ control: methods.control, name: 'allowedBuyerTypes' })
  const [chosenOption, applied] = useWatch({
    control: methods.control,
    name: ['option', 'applied'],
  })
  const moreInvalid = useHasFieldErrors(methods.control, ['option', 'applied'])
  const showOption = options.length > 1 || link?.option !== undefined
  const soldOption =
    showOption && chosenOption !== DEFAULT_OPTION
      ? (options.find(o => o.alias === chosenOption)?.name ?? chosenOption)
      : undefined

  const offersGate = useGate(entitlementCodes.OFFERS)
  const offersQuery = useQuery(listOffers, {}, { enabled: offersGate === 'open' })
  const offers = useMemo(
    () => (offersQuery.data?.offers ?? []).filter(offer => offer.standalone && !offer.archived),
    [offersQuery.data?.offers]
  )
  const offerGrants = useMemo(
    () => offers.flatMap(offer => grantsFromProto(offer.grants)),
    [offers]
  )
  const grantNames = useGrantNames(offerGrants)
  const couponsQuery = useQuery(listCoupons, {
    pagination: { perPage: 100, page: 0 },
    filter: ListCouponRequest_CouponFilter.ACTIVE,
  })
  const coupons = (couponsQuery.data?.coupons ?? []).filter(
    coupon => coupon.code && (coupon.planIds.length === 0 || coupon.planIds.includes(planId))
  )
  // The link's own, archived or out of the lists: kept selectable so the form shows it.
  const ownOffer =
    link?.offerId && !offers.some(offer => offer.id === link.offerId)
      ? { value: offerValue(link.offerId), label: link.offerName ?? link.offerId }
      : undefined
  const ownCoupon =
    link?.couponCode && !coupons.some(coupon => coupon.code === link.couponCode)
      ? { value: couponValue(link.couponCode), label: link.couponCode }
      : undefined
  const appliedName = (() => {
    const { offerId, couponCode } = appliedFields(applied)
    if (offerId) return offers.find(offer => offer.id === offerId)?.name ?? link?.offerName
    return couponCode
  })()
  const moreSummary = [soldOption, appliedName].filter(Boolean).join(' · ')

  const onSuccess = (res: { link?: PurchaseLink }) => {
    void invalidatePurchaseLinks(queryClient)
    if (link) toast.success('Purchase link updated')
    else if (res.link) onCreated(res.link)
    onClose()
  }
  const onError = (err: { rawMessage?: string }) => {
    // A refused offer or coupon is shown next to its select.
    if (err.rawMessage && /coupon|offer/i.test(err.rawMessage) && applied !== APPLIED_NONE) {
      methods.setError('applied', { message: err.rawMessage })
      return
    }
    toast.error(err.rawMessage || 'Could not save the purchase link')
  }

  const create = useMutation(createPurchaseLink, { onSuccess, onError })
  const update = useMutation(updatePurchaseLink, { onSuccess, onError })
  const isPending = create.isPending || update.isPending

  const onSubmit = (data: z.infer<typeof schema>) => {
    const fields = {
      name: data.name,
      allowCouponCodes: data.allowCouponCodes,
      ...appliedFields(data.applied),
      listed: data.listed,
      successUrl: data.successUrl || undefined,
      cancelUrl: data.cancelUrl || undefined,
      allowedBuyerTypes: AllowedBuyerTypes[data.allowedBuyerTypes],
      requireBillingAddress: data.requireBillingAddress,
      taxIdCollection: TaxIdCollection[data.taxIdCollection],
      option: data.option === DEFAULT_OPTION ? undefined : data.option,
    }
    if (link) update.mutate({ id: link.id, ...fields })
    else create.mutate({ planId, ...fields })
  }

  return (
    <SidePanel
      open
      onOpenChange={open => !open && onClose()}
      size="md"
      dirty={methods.formState.isDirty}
    >
      <Form {...methods}>
        <form
          onSubmit={methods.handleSubmit(onSubmit)}
          className="flex min-h-0 w-full flex-1 flex-col"
        >
          <SidePanelHeader
            title={link ? 'Edit purchase link' : 'New purchase link'}
            description="A public URL anyone can use to buy this plan."
          />
          <SidePanelBody>
            <SidePanelSection title="Link">
              <p className="text-[13px] text-muted-foreground">
                It creates the customer and sends them to checkout.
              </p>
              <InputFormField
                name="name"
                label="Name"
                control={methods.control}
                placeholder="e.g. Website pricing page"
                description="Internal, to tell your links apart."
              />
              <InputFormField
                name="successUrl"
                label="Success URL"
                control={methods.control}
                placeholder="https://example.com/welcome"
                description="Where buyers land after paying. Leave empty for the default confirmation page."
              />
              <InputFormField
                name="cancelUrl"
                label="Cancel URL"
                control={methods.control}
                placeholder="https://example.com/pricing"
                description="Where buyers go if they leave the checkout."
              />
            </SidePanelSection>
            <SidePanelSection title="Checkout">
              <SelectFormField name="allowedBuyerTypes" label="Buyers" control={methods.control}>
                {buyerTypeKeys.map(value => (
                  <SelectItem key={value} value={value}>
                    {buyerTypeLabels[value]}
                  </SelectItem>
                ))}
              </SelectFormField>

              {allowedBuyerTypes !== 'INDIVIDUALS_ONLY' && (
                <SelectFormField
                  name="taxIdCollection"
                  label="Company tax ID"
                  control={methods.control}
                >
                  {taxIdKeys.map(value => (
                    <SelectItem key={value} value={value}>
                      {taxIdLabels[value]}
                    </SelectItem>
                  ))}
                </SelectFormField>
              )}
              <SwitchFormField
                name="requireBillingAddress"
                control={methods.control}
                label="Require a billing address"
                description="Buyers enter their full address. When off, only their country is required, unless the default invoicing entity requires billing information at checkout."
              />

              <SwitchFormField
                name="allowCouponCodes"
                control={methods.control}
                label="Allow coupon codes"
                description="Buyers can enter a coupon code at checkout."
              />
              {showListed && (
                <SwitchFormField
                  name="listed"
                  control={methods.control}
                  label="Offer in licensed software"
                  disabled={!planIssuesLicense && !listed}
                  description={
                    planIssuesLicense
                      ? 'Licensed installations list this link as a way to subscribe, and get their license once the purchase completes.'
                      : 'Only for plans that issue licenses: turn on "Issues a license" in the plan settings first.'
                  }
                />
              )}
              <AdvancedSection
                label="More options"
                summary={moreSummary}
                defaultOpen={link?.option !== undefined || appliedValue(link) !== APPLIED_NONE}
                forceOpen={moreInvalid}
              >
                {showOption && (
                  <SelectFormField
                    name="option"
                    label="Option"
                    control={methods.control}
                    labelTooltip="What buyers subscribe to, among the plan's options."
                  >
                    <SelectItem value={DEFAULT_OPTION}>Default</SelectItem>
                    {options.map(option => (
                      <SelectItem key={option.id} value={option.alias}>
                        {option.name}
                      </SelectItem>
                    ))}
                    {link?.option !== undefined && !options.some(o => o.alias === link.option) && (
                      <SelectItem value={link.option}>{link.option} (no longer sold)</SelectItem>
                    )}
                  </SelectFormField>
                )}
                <SelectFormField
                  name="applied"
                  label="Applied at purchase"
                  control={methods.control}
                >
                  <SelectItem value={APPLIED_NONE}>None</SelectItem>
                  {(offers.length > 0 || ownOffer) && (
                    <SelectGroup>
                      <SelectLabel>Offers</SelectLabel>
                      {offers.map(offer => (
                        <SelectItem key={offer.id} value={offerValue(offer.id)}>
                          {offer.name} · {offerSummary(offer, grantNames)}
                        </SelectItem>
                      ))}
                      {ownOffer && (
                        <SelectItem value={ownOffer.value}>
                          {ownOffer.label}
                          {link?.appliedArchived ? ' (archived)' : ''}
                        </SelectItem>
                      )}
                    </SelectGroup>
                  )}
                  {(coupons.length > 0 || ownCoupon) && (
                    <SelectGroup>
                      <SelectLabel>Coupons</SelectLabel>
                      {coupons.map(coupon => (
                        <SelectItem key={coupon.id} value={couponValue(coupon.code)}>
                          {coupon.code} · {couponGivesLabel(coupon)}
                        </SelectItem>
                      ))}
                      {ownCoupon && (
                        <SelectItem value={ownCoupon.value}>
                          {ownCoupon.label}
                          {link?.appliedArchived ? ' (archived)' : ''}
                        </SelectItem>
                      )}
                    </SelectGroup>
                  )}
                </SelectFormField>
              </AdvancedSection>
            </SidePanelSection>
          </SidePanelBody>
          <SidePanelFooter>
            <SidePanelCancel />
            <Button
              type="submit"
              variant="primary"
              size="sm"
              data-panel-primary
              disabled={isPending || (!!link && !methods.formState.isDirty)}
            >
              {isPending ? 'Saving…' : link ? 'Save changes' : 'Create link'}
            </Button>
          </SidePanelFooter>
        </form>
      </Form>
    </SidePanel>
  )
}
