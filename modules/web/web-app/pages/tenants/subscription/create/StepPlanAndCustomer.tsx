import { skipToken } from '@connectrpc/connect-query'
import { Button, Form, GenericFormField, Label } from '@ui/components'
import { useAtom, useSetAtom } from 'jotai'
import { useEffect, useMemo, useRef, useState } from 'react'
import { useSearchParams } from 'react-router'
import { useWizard } from 'react-use-wizard'
import { z } from 'zod'

import { FIELD_LABEL } from '@/components/form/fieldStyles'
import { AddOnsTable, CouponsList } from '@/features/addons/AddOnCouponSelector'
import { CustomerSelect } from '@/features/customers/CustomerSelect'
import { SelectionGrantsEditor } from '@/features/entitlements/rows/DraftGrantsEditor'
import { SubscribablePlanVersionSelect } from '@/features/plans/SubscribablePlanVersionSelect'
import { useResourceTypes } from '@/features/resources/hooks'
import { SubscribedFor } from '@/features/subscriptions/SubscribedFor'
import { CreateSubscriptionPriceComponents } from '@/features/subscriptions/pricecomponents/CreateSubscriptionPriceComponents'
import { OptionSelect } from '@/features/subscriptions/pricecomponents/OptionSelect'
import { pricingTransitions } from '@/features/subscriptions/pricecomponents/PriceComponentsLogic'
import { useBasePath } from '@/hooks/useBasePath'
import { useZodForm } from '@/hooks/useZodForm'
import { useQuery } from '@/lib/connectrpc'
import { env } from '@/lib/env'
import { createSubscriptionAtom, resourceFor } from '@/pages/tenants/subscription/create/state'
import { useSubscriptionSale } from '@/pages/tenants/subscription/create/useSubscriptionSale'
import { listAddOns } from '@/rpc/api/addons/v1/addons-AddOnsService_connectquery'
import { listCoupons } from '@/rpc/api/coupons/v1/coupons-CouponsService_connectquery'
import { ListCouponRequest_CouponFilter } from '@/rpc/api/coupons/v1/coupons_pb'
import { getPlanWithVersionByVersionId } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'
import { listPriceComponents } from '@/rpc/api/pricecomponents/v1/pricecomponents-PriceComponentsService_connectquery'

import { StepActions } from './StepActions'
import { StepSection, StepSections } from './StepSection'
import { subscriptionStartedAtom } from './leaveGuard'

// TODO confirm & reset form on leave
export const StepPlanAndCustomer = () => {
  const { nextStep } = useWizard()
  const basePath = useBasePath()
  const [state, setState] = useAtom(createSubscriptionAtom)
  const [searchParams] = useSearchParams()
  const [isValid, setIsValid] = useState(true)
  const [validationErrors, setValidationErrors] = useState<string[]>([])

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
  const [entitlementActions, setEntitlementActions] = useState<HTMLDivElement | null>(null)

  // Picking a customer or a plan starts the subscription: leaving then asks first.
  const setStarted = useSetAtom(subscriptionStartedAtom)
  useEffect(() => {
    if (customerId || planVersionId) setStarted(true)
  }, [customerId, planVersionId, setStarted])

  const { hasTypes } = useResourceTypes()
  const [resourceId, setResourceId] = useState(() =>
    customerId ? resourceFor(customerId, state, customerIdFromUrl, resourceIdFromUrl) : undefined
  )
  const [awaitingResource, setAwaitingResource] = useState(false)
  const prevCustomerId = useRef(customerId)
  useEffect(() => {
    if (customerId === prevCustomerId.current) return
    prevCustomerId.current = customerId
    setResourceId(
      customerId ? resourceFor(customerId, state, customerIdFromUrl, resourceIdFromUrl) : undefined
    )
  }, [customerId, state, customerIdFromUrl, resourceIdFromUrl])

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
      }))
    }
    prevPlanVersionId.current = planVersionId
  }, [planVersionId, setState])

  const addOnsQuery = useQuery(
    listAddOns,
    planVersionId
      ? {
          planVersionId,
          pagination: {
            perPage: 100,
            page: 0,
          },
        }
      : skipToken
  )
  const couponsQuery = useQuery(listCoupons, {
    pagination: {
      perPage: 100,
      page: 0,
    },
    filter: ListCouponRequest_CouponFilter.ACTIVE,
  })

  const planQuery = useQuery(
    getPlanWithVersionByVersionId,
    { localId: planVersionId! },
    { enabled: !!planVersionId }
  )
  const sale = useSubscriptionSale({ planVersionId, customerId, option: state.option })

  const selectedPlan = planQuery.data?.plan?.plan
  const selectedPlanId = selectedPlan?.id
  const asksSubscribedFor = !!customerId && !!selectedPlan && hasTypes

  const availableAddOns = addOnsQuery.data?.addOns || []
  const availableCoupons = couponsQuery.data?.coupons || []

  const isCouponAvailableForPlan = (coupon: (typeof availableCoupons)[0]) => {
    if (!coupon.planIds || coupon.planIds.length === 0) return true
    if (!selectedPlanId) return true
    return coupon.planIds.includes(selectedPlanId)
  }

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

  const removedProductIds = useMemo(() => {
    const removedSet = new Set(state.components.removed)
    return planComponents.filter(c => removedSet.has(c.id) && c.productId).map(c => c.productId!)
  }, [state.components.removed, planComponents])

  const onSubmit = async (data: z.infer<typeof schema>) => {
    setState({ ...state, ...data, resourceId })
    nextStep()
  }

  return (
    <Form {...methods}>
      <form onSubmit={methods.handleSubmit(onSubmit)}>
        <StepSections>
          <StepSection
            title="Create a subscription"
            description="Choose the customer, then the plan they'll be billed on."
          >
            {/* The quote builder's fields: one per row, the customer first. */}
            <div className="grid grid-cols-1 gap-4">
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
              <GenericFormField
                control={methods.control}
                layout="vertical"
                label="Plan"
                name="planVersionId"
                description={sale.currency ? `Priced in ${sale.currency}` : undefined}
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
              {planVersionId && sale.options.length > 1 && (
                <div className="space-y-1">
                  <Label className={FIELD_LABEL}>Option</Label>
                  <OptionSelect
                    options={sale.options}
                    value={sale.option}
                    onChange={handle =>
                      setState(prev => pricingTransitions.changeOption(prev, handle))
                    }
                    className="w-full"
                  />
                </div>
              )}
              {customerId && selectedPlan && hasTypes && (
                <div className="space-y-1">
                  <Label className={FIELD_LABEL}>Subscribed for</Label>
                  <SubscribedFor
                    // Its mode starts from the plan's "Sold for": a new plan or customer resets it.
                    key={`${customerId}:${selectedPlan.soldForResourceTypeId ?? ''}`}
                    customerId={customerId}
                    planName={selectedPlan.name}
                    soldForTypeId={selectedPlan.soldForResourceTypeId}
                    value={resourceId}
                    onChange={setResourceId}
                    onAwaitingResourceChange={setAwaitingResource}
                  />
                </div>
              )}
            </div>
          </StepSection>

          {planVersionId && customerId && sale.currency && sale.components && (
            <StepSection
              title="Pricing"
              description="The price components this subscription is billed on."
            >
              <CreateSubscriptionPriceComponents
                planComponents={sale.components}
                currency={sale.currency}
                planVersionId={planVersionId}
                onValidationChange={(valid, errors) => {
                  setIsValid(valid)
                  setValidationErrors(errors)
                }}
              />
            </StepSection>
          )}

          {planVersionId && customerId && (
            <StepSection
              title="Add-ons"
              description="Extras on top of the plan, billed with this subscription."
            >
              <AddOnsTable
                selectedAddOns={state.addOns}
                onAddOnAdd={id =>
                  setState(prev => ({
                    ...prev,
                    addOns: [...prev.addOns, { addOnId: id, quantity: 1 }],
                  }))
                }
                onAddOnRemove={id =>
                  setState(prev => ({
                    ...prev,
                    addOns: prev.addOns.filter(a => a.addOnId !== id),
                  }))
                }
                onAddOnQuantityChange={(id, qty) =>
                  setState(prev => ({
                    ...prev,
                    addOns: prev.addOns.map(a => (a.addOnId === id ? { ...a, quantity: qty } : a)),
                  }))
                }
                availableAddOns={availableAddOns}
                currency={sale.currency}
              />
            </StepSection>
          )}

          {planVersionId && customerId && (
            <StepSection
              title="Discounts"
              description="Coupons that take money off this subscription."
            >
              <CouponsList
                selectedCoupons={state.coupons}
                onCouponAdd={id =>
                  setState(prev => ({
                    ...prev,
                    coupons: [...prev.coupons, { couponId: id }],
                  }))
                }
                onCouponRemove={id =>
                  setState(prev => ({
                    ...prev,
                    coupons: prev.coupons.filter(c => c.couponId !== id),
                  }))
                }
                availableCoupons={availableCoupons}
                isCouponAvailable={isCouponAvailableForPlan}
              />
            </StepSection>
          )}

          {planVersionId && customerId && env.entitlementsEnabled && (
            <StepSection
              title="Entitlements"
              description="The feature access this subscription grants."
              // The editor's Pin all and Add sit beside the title, not on a row of their own.
              actions={<div ref={setEntitlementActions} className="contents" />}
            >
              <SelectionGrantsEditor
                selection={{
                  planVersionId,
                  addOnIds: state.addOns.map(a => a.addOnId),
                  extraProductIds,
                  removedProductIds,
                }}
                drafts={state.entitlements}
                onChange={next => setState(prev => ({ ...prev, entitlements: next }))}
                actionsTarget={entitlementActions}
              />
            </StepSection>
          )}
        </StepSections>

        <StepActions>
          <Button
            type="submit"
            variant="primary"
            size="sm"
            disabled={
              !planVersionId || !customerId || !isValid || (asksSubscribedFor && awaitingResource)
            }
            title={!isValid ? validationErrors.join(', ') : undefined}
          >
            Next
          </Button>
        </StepActions>
      </form>
    </Form>
  )
}

const schema = z.object({
  planVersionId: z.string(),
  customerId: z.string(),
})
