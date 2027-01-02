import { equals } from '@bufbuild/protobuf'
import { skipToken } from '@connectrpc/connect-query'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@md/ui'
import { Alert, AlertDescription, Button, Form, GenericFormField, Label } from '@ui/components'
import { addDays, differenceInCalendarMonths, format } from 'date-fns'
import { useAtom, useSetAtom } from 'jotai'
import { CircleAlert, Gift, Ticket } from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { useSearchParams } from 'react-router'
import { useWizard } from 'react-use-wizard'
import { z } from 'zod'

import { FIELD_LABEL } from '@/components/form/fieldStyles'
import { Slot, hasSlot, slotItems } from '@/edition'
import { scopeOptionsWithPending } from '@/features/billing/minimumCommitment'
import { CustomerSelect } from '@/features/customers/CustomerSelect'
import { SelectionGrantsEditor } from '@/features/entitlements/rows/DraftGrantsEditor'
import { useGrantNames } from '@/features/offers/GrantChips'
import { grantsFromProto } from '@/features/offers/grants'
import { offerSummary } from '@/features/offers/offers'
import { SubscribablePlanVersionSelect } from '@/features/plans/SubscribablePlanVersionSelect'
import { THIS_PLAN } from '@/features/plans/trial/trialTerms'
import { DiscountRow } from '@/features/pricing/lines/Island'
import { LinesEditor } from '@/features/pricing/lines/LinesEditor'
import { phaseBaseline } from '@/features/pricing/lines/baseline'
import { SECTION_TITLE, PERIOD_WORDS } from '@/features/pricing/lines/editorStyles'
import { couponGivesLabel } from '@/features/productCatalog/coupons/discountLabel'
import { commitmentStep } from '@/features/quotes/editor/CommitmentMenu'
import { EntitlementsPanel } from '@/features/quotes/editor/EntitlementsBlock'
import { lengthWords, newTerm, withLength } from '@/features/quotes/editor/quoteSchedule'
import { editorLines } from '@/features/quotes/editor/quoteV2'
import { useResourceTypes } from '@/features/resources/hooks'
import { SubscribedFor } from '@/features/subscriptions/SubscribedFor'
import { salesCadence } from '@/features/subscriptions/pricecomponents/ChargeDialogs'
import { OptionSelect } from '@/features/subscriptions/pricecomponents/OptionSelect'
import {
  deriveFeeType,
  pricingConfigurationErrors,
  pricingTransitions,
} from '@/features/subscriptions/pricecomponents/PriceComponentsLogic'
import { useBasePath } from '@/hooks/useBasePath'
import { useCustomerCalendar } from '@/hooks/useCustomerCalendar'
import { entitlementCodes, useEntitlement, useListed } from '@/hooks/useEntitlement'
import { useZodForm } from '@/hooks/useZodForm'
import { useQuery } from '@/lib/connectrpc'
import { env } from '@/lib/env'
import {
  createSubscriptionAtom,
  phaseFiguresAtom,
  resourceFor,
  withCustomerToday,
  withStart,
} from '@/pages/tenants/subscription/create/state'
import { useSubscriptionSale } from '@/pages/tenants/subscription/create/useSubscriptionSale'
import { listAddOns } from '@/rpc/api/addons/v1/addons-AddOnsService_connectquery'
import { listCoupons } from '@/rpc/api/coupons/v1/coupons-CouponsService_connectquery'
import { ListCouponRequest_CouponFilter } from '@/rpc/api/coupons/v1/coupons_pb'
import { getOffer, getPlanStartOffer } from '@/rpc/api/offers/v1/offers-OffersService_connectquery'
import { PlanType } from '@/rpc/api/plans/v1/models_pb'
import { getPlanWithVersionByVersionId } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'
import { listPriceComponents } from '@/rpc/api/pricecomponents/v1/pricecomponents-PriceComponentsService_connectquery'
import { QuoteTermSchema } from '@/rpc/api/subscriptionphases/v1/models_pb'
import { ActivationCondition } from '@/rpc/api/subscriptions/v1/models_pb'

import { BillingConfiguration, billingStartOf, useSaleCharges } from './BillingConfiguration'
import { EndSegment, SpanHeading, StartSegment } from './SpanControls'
import { StepActions } from './SubscriptionEditor'
import { useSubscriptionTrial } from './SubscriptionTrialCard'
import { subscriptionStartedAtom } from './leaveGuard'
import { pickStartOffer, startOfferIssue, trialEndOf } from './trial'
import { useCreatePreview } from './useCreatePreview'

import type { TrialSource } from './trial'
import type { PlanTermSource, StartTargets } from '@/edition/types'
import type { DiscountChoices } from '@/features/pricing/lines/DiscountMenu'
import type { AddOnSelection } from '@/features/pricing/lines/addOnPrice'
import type { PriceComponentsState } from '@/features/subscriptions/pricecomponents/PriceComponentsLogic'
import type { Dispatch, SetStateAction } from 'react'

const noDefaultTerm: PlanTermSource['useDefaultTerm'] = () => undefined

const DEAL_FORM = 'subscription-deal'

const noCatalogOffers = (): DiscountChoices['offers'] => []

/**
 * The new subscription in one page: the customer and the plan, then what it bills (its trial, its
 * phases with their pricing, discounts and minimum) and how it bills. Review comes next.
 */
export const StepPlanAndCustomer = () => {
  const { nextStep } = useWizard()
  const basePath = useBasePath()
  const [state, setState] = useAtom(createSubscriptionAtom)
  const [figures, setFigures] = useAtom(phaseFiguresAtom)
  const [searchParams] = useSearchParams()
  const { hasTypes } = useResourceTypes()

  const customerIdFromUrl = searchParams.get('customerId')
  const planVersionIdFromUrl = searchParams.get('planVersionId')
  const resourceIdFromUrl = searchParams.get('resourceId')

  const methods = useZodForm({
    schema: schema,
    defaultValues: {
      customerId: state.customerId || customerIdFromUrl || undefined,
      planVersionId: state.planVersionId || planVersionIdFromUrl || undefined,
    },
  })

  const [customerId, planVersionId] = methods.watch(['customerId', 'planVersionId'])
  const [startTargets, setStartTargets] = useState<StartTargets>()
  const [awaitingResource, setAwaitingResource] = useState(false)

  // The customer and plan picked are the state's as soon as picked: the summary and the
  // previews read them there.
  useEffect(() => {
    setState(prev =>
      prev.customerId === customerId && prev.planVersionId === planVersionId
        ? prev
        : {
            ...prev,
            customerId,
            planVersionId,
            resourceId: customerId
              ? resourceFor(customerId, prev, customerIdFromUrl, resourceIdFromUrl)
              : undefined,
          }
    )
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [customerId, planVersionId])

  const { today } = useCustomerCalendar(customerId)
  useEffect(() => {
    if (today) setState(prev => withCustomerToday(prev, today))
  }, [today, setState])

  // Picking a customer or a plan starts the subscription: leaving then asks first.
  const setStarted = useSetAtom(subscriptionStartedAtom)
  useEffect(() => {
    if (customerId || planVersionId) setStarted(true)
  }, [customerId, planVersionId, setStarted])

  // Reset component configs when switching plans to avoid stale component IDs
  const prevPlanVersionId = useRef(planVersionId)
  useEffect(() => {
    if (prevPlanVersionId.current && planVersionId !== prevPlanVersionId.current) {
      setState(prev => ({
        ...prev,
        option: undefined,
        components: { parameterized: [], overridden: [], extra: [], removed: [] },
        netTerms: undefined,
        phases: undefined,
        // The new plan's commitment and its phases, not one chosen for the plan before.
        term: undefined,
        startOfferMode: 'plan',
        startOfferId: undefined,
        trialMode: 'plan',
        trialEnd: undefined,
        portal: undefined,
      }))
      setFigures(undefined)
    }
    prevPlanVersionId.current = planVersionId
  }, [planVersionId, setState, setFigures])

  const addOnsQuery = useQuery(
    listAddOns,
    planVersionId ? { planVersionId, pagination: { perPage: 100, page: 0 } } : skipToken
  )
  const couponsQuery = useQuery(listCoupons, {
    pagination: { perPage: 100, page: 0 },
    filter: ListCouponRequest_CouponFilter.ACTIVE,
  })
  const planQuery = useQuery(
    getPlanWithVersionByVersionId,
    { localId: planVersionId! },
    { enabled: !!planVersionId }
  )
  const sale = useSubscriptionSale({
    planVersionId,
    customerId,
    option: state.option,
    currency: state.currency,
    components: state.components,
    addOns: state.addOns,
  })

  const plan = planQuery.data?.plan?.plan
  const selectedPlanId = plan?.id
  const asksSubscribedFor = !!customerId && !!plan && hasTypes
  const availableAddOns = addOnsQuery.data?.addOns || []
  const availableCoupons = couponsQuery.data?.coupons || []

  const planComponentsQuery = useQuery(
    listPriceComponents,
    planVersionId ? { planVersionId } : skipToken
  )
  const planComponents = useMemo(
    () => planComponentsQuery.data?.components ?? [],
    [planComponentsQuery.data?.components]
  )

  // Collect product ids from in-flight (not-yet-persisted) extra and overridden price components.
  // Only components with an existing productId contribute — new-product refs have no id yet.
  const extraProductIds = useMemo(() => {
    const ids = new Set<string>()
    for (const c of state.components.extra) {
      if (c.productId) ids.add(c.productId)
    }
    for (const c of state.components.overridden) {
      if (c.productId) ids.add(c.productId)
    }
    return Array.from(ids)
  }, [state.components.extra, state.components.overridden])

  // The lines in the shared editor: the plan's charges as bought, the fees added, the add-ons.
  const saleComponents = sale.components
  const pricingErrors = saleComponents ? pricingConfigurationErrors(saleComponents, state) : []
  const offerIssue = startOfferIssue(state)
  const validationErrors = [...pricingErrors, ...(offerIssue ? [offerIssue] : [])]
  const isValid = validationErrors.length === 0
  const setPricing: Dispatch<SetStateAction<PriceComponentsState>> = action =>
    setState(prev => ({ ...prev, ...(typeof action === 'function' ? action(prev) : action) }))
  const setAddOns: Dispatch<SetStateAction<AddOnSelection[]>> = action =>
    setState(prev => ({
      ...prev,
      addOns: typeof action === 'function' ? action(prev.addOns) : action,
    }))
  const lines = saleComponents
    ? editorLines(saleComponents, state, state.addOns, availableAddOns)
    : []

  // Seats start at one: a count to change, not one to fill in.
  useEffect(() => {
    if (!saleComponents) return
    const unset = saleComponents.filter(
      c =>
        deriveFeeType(c) === 'slot' &&
        state.components.parameterized.find(p => p.componentId === c.id)?.initialSlotCount ===
          undefined
    )
    if (unset.length)
      setState(prev =>
        unset.reduce(
          (next, c) => pricingTransitions.updateConfiguration(next, c.id, { initialSlotCount: 1 }),
          prev
        )
      )
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [saleComponents])

  const planVersion = planQuery.data?.plan?.version
  const isFreePlan = plan?.planType === PlanType.FREE
  const saleCharges = useSaleCharges(state)

  // The plan's start offer the customer already had: asked by default, it is left out.
  const preview = useCreatePreview(state)
  const alreadyHad =
    state.startOfferMode === 'plan' && customerId ? preview.data?.startOfferAlreadyHad : undefined

  // The start offer: the plan's, none, or a catalog offer in its place (the edition's).
  const startOfferQuery = useQuery(
    getPlanStartOffer,
    selectedPlanId ? { planId: selectedPlanId } : skipToken
  )
  const planStartOffer = startOfferQuery.data?.startOffer?.offer
  const catalogOffer = useQuery(
    getOffer,
    state.startOfferMode === 'catalog' && state.startOfferId
      ? { id: state.startOfferId }
      : skipToken
  ).data?.offer
  const grantNames = useGrantNames(
    useMemo(
      () => [
        ...grantsFromProto(planStartOffer?.grants ?? []),
        ...grantsFromProto(catalogOffer?.grants ?? []),
      ],
      [planStartOffer, catalogOffer]
    )
  )
  const useCatalogChoices = slotItems('subscriptionCreate.offer')[0]?.useChoices ?? noCatalogOffers
  const catalogChoices = useCatalogChoices({
    planId: selectedPlanId,
    pickedId: state.startOfferMode === 'catalog' ? state.startOfferId : undefined,
    onPick: offer =>
      setState(prev => ({
        ...prev,
        ...pickStartOffer({ mode: 'catalog', id: offer.id }, !!offer.trial),
      })),
  })

  // The offers a free trial can come from: the plan's start offer, the catalog's with a trial.
  const chosenOffer =
    state.startOfferMode === 'plan' && !alreadyHad
      ? planStartOffer
      : state.startOfferMode === 'catalog'
        ? catalogOffer
        : undefined
  const trialSources: TrialSource[] = [
    ...(planStartOffer?.trial && !alreadyHad
      ? [
          {
            key: 'plan',
            group: 'plan' as const,
            name: planStartOffer.name,
            detail: offerSummary(planStartOffer, grantNames),
            trial: planStartOffer.trial,
          },
        ]
      : []),
    ...(state.startOfferMode === 'catalog' && catalogOffer?.trial
      ? [
          {
            key: catalogOffer.id,
            group: 'catalog' as const,
            name: catalogOffer.name,
            detail: offerSummary(catalogOffer, grantNames),
            trial: catalogOffer.trial,
          },
        ]
      : []),
    ...catalogChoices.flatMap(c =>
      c.trial
        ? [
            {
              key: c.id,
              group: 'catalog' as const,
              name: c.name,
              detail: c.detail ?? '',
              trial: c.trial,
            },
          ]
        : []
    ),
  ]
  // The chosen offer gives the trial: one line for both, not a discount of its own.
  const trialOffer = chosenOffer?.trial
    ? {
        name: chosenOffer.name,
        gives:
          chosenOffer.grants.length > 0
            ? offerSummary({ grants: chosenOffer.grants }, grantNames)
            : undefined,
        source:
          state.startOfferMode === 'catalog'
            ? `Catalog offer${planStartOffer ? `, in place of the ${plan?.name ?? ''} plan’s` : ''}`
            : `Start offer of the ${plan?.name ?? ''} plan`,
      }
    : undefined

  // The trial before the first phase; a free plan's is its reverse trial.
  const trial = useSubscriptionTrial({
    planId: selectedPlanId,
    planName: plan?.name,
    planTrial: planQuery.data?.plan?.trial?.terms,
    planLoaded: planQuery.isSuccess,
    isFreePlan,
    withheld: !!alreadyHad,
    sources: trialSources,
    offer: trialOffer,
    onRemoveOffer: () =>
      setState(prev => ({
        ...prev,
        startOfferMode: 'none',
        startOfferId: undefined,
        trialMode: 'none',
        trialDuration: undefined,
        trialUntil: undefined,
        trialFeaturesOf: undefined,
        trialEnd: undefined,
      })),
  })

  // A plan without a start offer has none to give.
  useEffect(() => {
    if (startOfferQuery.isSuccess && !planStartOffer)
      setState(prev =>
        prev.startOfferMode === 'plan'
          ? {
              ...prev,
              startOfferMode: 'none',
              trialMode: prev.trialMode === 'plan' ? 'none' : prev.trialMode,
            }
          : prev
      )
  }, [startOfferQuery.isSuccess, planStartOffer, setState])

  /** The offer taken off: its trial, when it ran, stays as one of the subscription's own. */
  const removeOffer = () =>
    setState(prev => {
      const offerTrial =
        prev.startOfferMode === 'catalog' ? catalogOffer?.trial : planStartOffer?.trial
      return {
        ...prev,
        startOfferMode: 'none',
        startOfferId: undefined,
        ...(prev.trialMode === 'plan' && offerTrial && !alreadyHad
          ? {
              trialMode: 'custom' as const,
              trialDuration: offerTrial.durationDays,
              trialFeaturesOf: offerTrial.trialPlanId ?? THIS_PLAN,
              trialEnd: trialEndOf(offerTrial),
            }
          : {}),
      }
    })

  const offerRow =
    trialOffer && trial.hasTrial ? undefined : state.startOfferMode === 'plan' &&
      planStartOffer &&
      alreadyHad ? (
      <DiscountRow
        icon={<Gift />}
        title={planStartOffer.name}
        meta={`Start offer of the ${plan?.name ?? ''} plan · Already had, not given`}
        onRemove={removeOffer}
      />
    ) : state.startOfferMode === 'plan' && planStartOffer && planStartOffer.grants.length > 0 ? (
      <DiscountRow
        icon={<Gift />}
        title={planStartOffer.name}
        meta={`Start offer of the ${plan?.name ?? ''} plan · ${offerSummary({ grants: planStartOffer.grants }, grantNames)}`}
        onRemove={removeOffer}
      />
    ) : state.startOfferMode === 'catalog' && catalogOffer ? (
      <DiscountRow
        icon={<Gift />}
        title={catalogOffer.name}
        meta={`Catalog offer${planStartOffer ? `, in place of the ${plan?.name ?? ''} plan’s` : ''} · ${offerSummary(catalogOffer, grantNames)}`}
        onRemove={removeOffer}
      />
    ) : undefined

  const appliedCoupons = state.coupons.flatMap(c => {
    const coupon = availableCoupons.find(x => x.id === c.couponId)
    return coupon ? [coupon] : []
  })
  const discountChoices: DiscountChoices = {
    offers: [
      ...(planStartOffer && planStartOffer.grants.length > 0 && state.startOfferMode !== 'plan'
        ? [
            {
              id: 'plan',
              name: planStartOffer.name,
              detail: `${offerSummary({ grants: planStartOffer.grants }, grantNames)} · ${plan?.name} plan`,
              onPick: () =>
                setState(prev => ({
                  ...prev,
                  ...pickStartOffer({ mode: 'plan' }, !!planStartOffer.trial && !alreadyHad),
                })),
            },
          ]
        : []),
      ...catalogChoices,
    ],
    coupons: availableCoupons
      .filter(
        c =>
          !state.coupons.some(s => s.couponId === c.id) &&
          (!c.planIds?.length || !selectedPlanId || c.planIds.includes(selectedPlanId))
      )
      .map(c => ({
        id: c.id,
        code: c.code,
        detail: c.description || couponGivesLabel(c),
        onPick: () =>
          setState(prev => ({ ...prev, coupons: [...prev.coupons, { couponId: c.id }] })),
      })),
  }
  const discountRows = (
    <>
      {offerRow}
      {appliedCoupons.map(coupon => (
        <DiscountRow
          key={coupon.id}
          icon={<Ticket />}
          title={coupon.code}
          meta={`Coupon · ${coupon.description || couponGivesLabel(coupon)}`}
          onRemove={() =>
            setState(prev => ({
              ...prev,
              coupons: prev.coupons.filter(c => c.couponId !== coupon.id),
            }))
          }
        />
      ))}
    </>
  )

  // The minimum is the plan's unless set here, in the plan's currency, as the review shows it.
  const minimumListed = useListed(entitlementCodes.MINIMUM_COMMITMENTS)
  const minimumCommitment =
    !isFreePlan &&
    planVersion?.currency &&
    minimumListed &&
    hasSlot('subscriptionCreate.minimumCommitment')
      ? (addTarget: HTMLElement | null) => (
          <Slot
            name="subscriptionCreate.minimumCommitment"
            period={PERIOD_WORDS[salesCadence(saleComponents ?? [])]}
            currency={planVersion.currency}
            allowDrop
            allowPending
            planName={plan?.name}
            addTarget={addTarget}
            components={scopeOptionsWithPending([
              // What this subscription bills: the plan's charges left in, the fees added.
              ...planComponents.filter(c => !state.components.removed.includes(c.id)),
              ...state.components.extra.map(e => ({ name: e.name, productId: e.productId })),
            ])}
            planDefault={planVersion.minimumCommitment}
            override={state.minimumOverride}
            dropped={!!state.dropMinimum}
            onChange={({ override, dropped }) =>
              setState(prev => ({ ...prev, minimumOverride: override, dropMinimum: dropped }))
            }
          />
        )
      : undefined

  const removedProductIds = useMemo(() => {
    const removedSet = new Set(state.components.removed)
    return planComponents.filter(c => removedSet.has(c.id) && c.productId).map(c => c.productId!)
  }, [state.components.removed, planComponents])

  const features =
    planVersionId && env.entitlementsEnabled
      ? (addTarget: HTMLElement | null) => (
          <SelectionGrantsEditor
            selection={{
              planVersionId,
              addOnIds: state.addOns.map(a => a.addOnId),
              extraProductIds,
              removedProductIds,
            }}
            drafts={state.entitlements}
            onChange={next => setState(prev => ({ ...prev, entitlements: next }))}
            inline
            addLabel="Add entitlement"
            islandAddTarget={addTarget}
          />
        )
      : undefined

  const onSubmit = async (data: z.infer<typeof schema>) => {
    setState(prev => ({
      ...prev,
      ...data,
      resourceId: resourceFor(data.customerId, prev, customerIdFromUrl, resourceIdFromUrl),
    }))
    nextStep()
  }

  const ready = Boolean(
    planVersionId && customerId && sale.currency && saleComponents && !sale.unsold
  )
  const hasPhases = (figures?.length ?? 0) > 1
  const trialDays = trial.hasTrial ? trial.days : 0
  const billingStart = billingStartOf(state, trialDays) ?? state.startDate

  // The commitment, chosen at Duration's end (Enterprise): the plan version's default term until
  // changed; its renewal and cancellation in Terms, under the pricing.
  const termsOffered = !isFreePlan && hasSlot('subscriptionCreate.term')
  const contractEntitled = useEntitlement('contract_terms')
  const useDefaultTerm = slotItems('plans.defaultTerm')[0]?.useDefaultTerm ?? noDefaultTerm
  const planTerm = useDefaultTerm(termsOffered ? planVersionId : undefined)
  const term = state.term === undefined ? planTerm : state.term.term
  const step = commitmentStep(saleComponents)
  const chooseCommitment = (months: number | undefined) =>
    setState(prev => {
      if (!months) return { ...prev, term: planTerm ? {} : undefined }
      const held = prev.term === undefined ? planTerm : prev.term.term
      const next = held ? withLength(held, months) : newTerm(months)
      // A commitment ends the subscription: no end date beside it.
      const same = planTerm && equals(QuoteTermSchema, next, planTerm)
      return { ...prev, endDate: undefined, term: same ? undefined : { term: next } }
    })
  // The last phase starts within the commitment: the server refuses one past its end.
  const lastPhaseStart =
    figures && figures.length > 1
      ? figures.slice(0, -1).reduce((sum, f) => sum + (f.months ?? 0), 0)
      : undefined
  const phaseClash =
    term && lastPhaseStart !== undefined && term.termMonths <= lastPhaseStart
      ? `${figures?.at(-1)?.label ?? 'The last phase'} starts after the commitment ends: make it longer than ${lengthWords(lastPhaseStart)}.`
      : undefined
  /** `min`: months from the billing start the commitment must pass, where the last phase starts. */
  const commitmentFrom = (min?: number) =>
    termsOffered && (contractEntitled || term)
      ? {
          months: term?.termMonths,
          renews: term?.autoRenew ?? true,
          planMonths: planTerm?.termMonths,
          step,
          min,
          onChoose: chooseCommitment,
        }
      : undefined
  // The phases module sets the schedule, its span included; a free plan has no phases.
  const scheduled = !isFreePlan && hasSlot('subscriptionCreate.schedule')
  // Charging nothing (a free plan, or every price at zero), there is nothing to pay at checkout,
  // unless its trial asks a card.
  const chargesNothing = isFreePlan || (!!saleCharges?.chargesNothing && !hasPhases)
  const checkoutAvailable = !chargesNothing || trial.hasTrial
  useEffect(() => {
    if (!checkoutAvailable && state.activationCondition === ActivationCondition.ON_CHECKOUT) {
      setState(prev => ({ ...prev, activationCondition: ActivationCondition.ON_START }))
    }
  }, [checkoutAvailable, state.activationCondition, setState])
  const startControl = (
    <StartSegment
      startDate={state.startDate}
      today={today}
      activation={state.activationCondition}
      checkoutAvailable={checkoutAvailable}
      onChange={patch => setState(prev => withStart(prev, patch, today))}
    />
  )

  return (
    <Form {...methods}>
      <form
        id={DEAL_FORM}
        onSubmit={methods.handleSubmit(onSubmit)}
        className="flex flex-col gap-8"
      >
        {/* The customer, then the plan once there is one. */}
        <section className="flex flex-col gap-4">
          <GenericFormField
            control={methods.control}
            layout="vertical"
            label="Customer"
            name="customerId"
            render={({ field }) => (
              <CustomerSelect
                value={field.value}
                onChange={field.onChange}
                variant="card"
                placeholder="Select a customer…"
              />
            )}
          />
          {customerId && (
            <GenericFormField
              control={methods.control}
              layout="vertical"
              label="Plan"
              name="planVersionId"
              render={({ field }) => (
                <SubscribablePlanVersionSelect
                  value={field.value}
                  onChange={field.onChange}
                  triggerClassName="w-full"
                  placeholder="Select a plan…"
                  createPlanHref={`${basePath}/plans/add-plan`}
                />
              )}
            />
          )}
          {planVersionId && customerId && sale.options.length > 1 && (
            <div className="space-y-1">
              <Label className={FIELD_LABEL}>Option</Label>
              <OptionSelect
                options={sale.options}
                value={sale.option}
                // The plan's phases are priced by option: another option reads them again.
                onChange={handle =>
                  setState(prev => ({
                    ...pricingTransitions.changeOption(prev, handle),
                    phases: undefined,
                  }))
                }
                className="w-full"
              />
            </div>
          )}
          {planVersionId && customerId && sale.choices && (
            <div className="space-y-1">
              <Label className={FIELD_LABEL}>Currency</Label>
              <Select
                value={sale.currency ?? ''}
                // Another currency prices the plan otherwise: its phases are read again.
                onValueChange={currency =>
                  setState(prev => ({ ...prev, currency, phases: undefined }))
                }
              >
                <SelectTrigger aria-label="Currency" className="w-full">
                  <SelectValue placeholder="Choose the currency it is sold in" />
                </SelectTrigger>
                <SelectContent>
                  {sale.choices.map(currency => (
                    <SelectItem key={currency} value={currency}>
                      {currency}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              <p className="text-xs text-muted-foreground">
                The customer has no currency yet: it takes this one once billed.
              </p>
            </div>
          )}
          {sale.unsold && plan && (
            <Alert variant="destructive">
              <AlertDescription>
                {sale.unsold.option
                  ? `This customer pays in ${sale.unsold.currency}, and the ${sale.unsold.option} option has no ${sale.unsold.currency} prices. Pick another option, or add ${sale.unsold.currency} prices to ${plan.name}.`
                  : `This customer pays in ${sale.unsold.currency}, and ${plan.name} has no ${sale.unsold.currency} prices. Add them to the plan, or pick another plan.`}
              </AlertDescription>
            </Alert>
          )}
          {asksSubscribedFor && plan && customerId && (
            <div className="space-y-1">
              <Label className={FIELD_LABEL}>Subscribed for</Label>
              <SubscribedFor
                // Its mode starts from the plan's "Sold for": a new plan or customer resets it.
                key={`${customerId}:${plan.soldForResourceTypeId ?? ''}`}
                customerId={customerId}
                planName={plan.name}
                soldForTypeId={plan.soldForResourceTypeId}
                value={state.resourceId}
                onChange={resourceId => setState(prev => ({ ...prev, resourceId }))}
                onAwaitingResourceChange={setAwaitingResource}
              />
            </div>
          )}
        </section>

        {ready && planVersionId && customerId && sale.currency && saleComponents && (
          <>
            <div aria-hidden className="border-t-[0.5px] border-foreground/13" />
            <section className="flex flex-col">
              <div className="mb-3 flex items-center justify-between gap-3">
                <h3 className={SECTION_TITLE}>Subscription details</h3>
                {trial.addButton}
              </div>
              <LinesEditor
                subject="subscription"
                planVersionId={planVersionId}
                currency={sale.currency}
                planComponents={saleComponents}
                pricing={state}
                setPricing={setPricing}
                pricingErrors={pricingErrors}
                lines={lines}
                addOns={state.addOns}
                setAddOns={setAddOns}
                availableAddOns={availableAddOns}
                minimumCommitment={minimumCommitment}
                discounts={{ rows: discountRows, choices: discountChoices }}
                onTargets={setStartTargets}
                trial={trial.card}
              />
              {/* Without phases to set, the lines' header still reads when it starts and ends. */}
              {!scheduled &&
                startTargets?.header &&
                createPortal(
                  <SpanHeading
                    start={startControl}
                    end={
                      <EndSegment
                        startDate={billingStart}
                        endDate={state.endDate}
                        onChange={endDate => setState(prev => ({ ...prev, endDate }))}
                        commitment={commitmentFrom()}
                      />
                    }
                  />,
                  startTargets.header
                )}
              {scheduled && (
                <Slot
                  // Read again for another option or currency: the start's prices fold into its lines.
                  key={`${sale.handle ?? ''}:${sale.currency}`}
                  name="subscriptionCreate.schedule"
                  planVersionId={planVersionId}
                  currency={sale.currency}
                  customerId={customerId}
                  // The option sold, the default one resolved: its phases and figures alike.
                  option={sale.handle}
                  baseline={phaseBaseline(
                    saleComponents,
                    state,
                    state.addOns,
                    availableAddOns,
                    setPricing
                  )}
                  startTargets={startTargets}
                  startDate={
                    state.activationCondition === ActivationCondition.ON_START
                      ? format(addDays(state.startDate, trialDays), 'yyyy-MM-dd')
                      : undefined
                  }
                  // When it starts and ends, where the pricing begins.
                  startControl={startControl}
                  endControl={
                    <EndSegment
                      startDate={billingStart}
                      endDate={state.endDate}
                      onChange={endDate => setState(prev => ({ ...prev, endDate }))}
                      commitment={commitmentFrom()}
                    />
                  }
                  renderEnd={(from, ending) => {
                    // The last phase's end is the commitment's: longer than where it starts.
                    const commitment = commitmentFrom(
                      ending ? differenceInCalendarMonths(from, billingStart) : undefined
                    )
                    return (
                      <EndSegment
                        startDate={commitment ? billingStart : from}
                        endDate={state.endDate}
                        ending={ending}
                        onChange={endDate => setState(prev => ({ ...prev, endDate }))}
                        commitment={commitment}
                      />
                    )
                  }}
                  commitmentMonths={term?.termMonths}
                  value={state.phases}
                  onChange={phases => setState(prev => ({ ...prev, phases }))}
                  onFigures={setFigures}
                />
              )}
            </section>
            {/* The contract's term: the plan's default unless changed; nothing when it has none
                and terms are not offered. */}
            {!isFreePlan && hasSlot('subscriptionCreate.term') && (
              <div className="border-t-[0.5px] border-foreground/13 pt-8 empty:hidden">
                <Slot
                  key={`term-${planVersionId}-${term?.termMonths ?? 0}`}
                  name="subscriptionCreate.term"
                  planVersionId={planVersionId}
                  currency={sale.currency}
                  value={state.term}
                  onChange={term => setState(prev => ({ ...prev, term }))}
                />
              </div>
            )}
            {/* What the subscription gives: the plan's features, and access granted on top. */}
            {features && (
              <>
                <div aria-hidden className="border-t-[0.5px] border-foreground/13" />
                <section className="flex flex-col gap-3">
                  <h3 className={SECTION_TITLE}>Entitlements</h3>
                  <EntitlementsPanel
                    selection={{
                      planVersionId,
                      addOnIds: state.addOns.map(a => a.addOnId),
                      extraProductIds,
                    }}
                  >
                    {features}
                  </EntitlementsPanel>
                </section>
              </>
            )}
            <div aria-hidden className="border-t-[0.5px] border-foreground/13" />
            <BillingConfiguration
              planId={selectedPlanId}
              trialDays={trialDays}
              hasPhases={hasPhases}
            />
          </>
        )}
      </form>

      <StepActions>
        {phaseClash && (
          <p className="mr-auto flex min-w-0 items-center gap-1.5 text-[13px] text-foreground/80">
            <CircleAlert className="size-3.5 shrink-0 text-warning" aria-hidden />
            <span className="truncate">{phaseClash}</span>
          </p>
        )}
        <Button
          type="submit"
          form={DEAL_FORM}
          variant="primary"
          size="sm"
          disabled={
            !planVersionId ||
            !customerId ||
            !!sale.unsold ||
            !isValid ||
            Boolean(phaseClash) ||
            (asksSubscribedFor && awaitingResource)
          }
          title={!isValid ? validationErrors.join(', ') : undefined}
        >
          Continue to review
        </Button>
      </StepActions>
    </Form>
  )
}

const schema = z.object({
  planVersionId: z.string(),
  customerId: z.string(),
})
