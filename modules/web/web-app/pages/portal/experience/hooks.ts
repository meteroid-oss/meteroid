import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import { useQueryClient } from '@tanstack/react-query'
import { useCallback, useContext, useMemo } from 'react'

import { slotItems } from '@/edition'
import { managesCustomerPortal, pagePortalToken } from '@/features/auth/portalToken'
import { portalCheckoutHref } from '@/features/checkout/utils/checkoutRedirect'
import { useQuery } from '@/lib/connectrpc'
import { PortalAccess } from '@/rpc/api/selfserve/v1/policy_pb'
import {
  getCustomerPortalOverview,
  listFeatureRequests,
  listInvoices,
  listLicenses,
  listUsageLimits,
} from '@/rpc/portal/customer/v1/customer-PortalCustomerService_connectquery'
import {
  cancelScheduledEvent,
  cancelSubscription,
  changeLevel,
  confirmPlanChange,
  getSubscriptionDetails,
  getUpcomingInvoice,
  listAdjustableComponents,
  listAvailableAddOns,
  listAvailablePlans,
  previewPlanChange,
  purchaseAddOn,
  updateAddOnQuantity,
  updateSeats,
} from '@/rpc/portal/subscription/v1/subscription-PortalSubscriptionService_connectquery'
import {
  AddOnPurchaseStatus,
  AdjustmentStatus,
  PlanChangeStatus,
} from '@/rpc/portal/subscription/v1/subscription_pb'
import {
  getBalances,
  getCreditOverview,
  listLedger,
} from '@/rpc/portal/wallets/v1/wallets-PortalWalletsService_connectquery'


import { PortalNavContext } from './context'
import { PortalBranding, PortalRoundness, PortalThemeMode } from './theme'

import type { AccountActions, PortalActions } from '@/rpc/api/selfserve/v1/policy_pb'
import type { CustomerPortalOverview } from '@/rpc/portal/customer/v1/models_pb'
import type {
  AvailablePlan,
  SubscriptionDetails,
} from '@/rpc/portal/subscription/v1/subscription_pb'
import type { DescMethodUnary } from '@bufbuild/protobuf'

const asThemeMode = (v?: string): PortalThemeMode | undefined =>
  v === 'light' || v === 'dark' ? v : undefined
const asRoundness = (v?: string): PortalRoundness | undefined =>
  v === 'Sharp' || v === 'Modern' || v === 'Rounded' ? v : undefined

/** The page's portal token (used to build cross-page links): from its URL, else the tab's. */
export const usePortalToken = (): string => {
  return useMemo(() => pagePortalToken(window.location) ?? '', [])
}

/** Whether the page's token may act, not only read: a read-only link hides the actions. */
export const useCanManagePortal = (): boolean => managesCustomerPortal(usePortalToken())

export const useFeatureRequests = () => useQuery(listFeatureRequests, {}, { retry: false })

/** Map the invoicing-entity fields on the overview to portal branding. */
export const brandingFromOverview = (overview?: CustomerPortalOverview): PortalBranding => ({
  companyName: overview?.invoicingEntityName,
  logoUrl: overview?.invoicingEntityLogoUrl,
  accent: overview?.invoicingEntityBrandColor,
  theme: asThemeMode(overview?.invoicingEntityThemeMode),
  roundness: asRoundness(overview?.invoicingEntityRoundness),
  showPoweredBy: overview?.showPoweredBy,
  testMode: overview?.testMode,
})

/**
 * Every read query the portal renders. After any mutation we invalidate the
 * whole set so all screens (overview/subscription list, detail, usage,
 * invoices) reflect the new state — not just the screen that triggered it.
 */
const PORTAL_QUERY_SCHEMAS: DescMethodUnary[] = [
  getCustomerPortalOverview,
  listInvoices,
  listLicenses,
  getSubscriptionDetails,
  listAvailablePlans,
  listAvailableAddOns,
  listAdjustableComponents,
  getUpcomingInvoice,
  getBalances,
  getCreditOverview,
  listLedger,
  listUsageLimits,
  listFeatureRequests,
]

/** Stale after a change, but not refetched: the open preview is of the change just made. */
const PORTAL_PREVIEW_SCHEMAS: DescMethodUnary[] = [previewPlanChange]

/** Invalidate all portal caches, the modules' included. Call after any mutating portal action. */
export const useInvalidatePortal = () => {
  const queryClient = useQueryClient()
  return useCallback(
    () =>
      Promise.all([
        ...[...PORTAL_QUERY_SCHEMAS, ...slotItems('portal.queries')].map(schema =>
          queryClient.invalidateQueries({
            queryKey: createConnectQueryKey({ schema, cardinality: undefined }),
          })
        ),
        ...PORTAL_PREVIEW_SCHEMAS.map(schema =>
          queryClient.invalidateQueries({
            queryKey: createConnectQueryKey({ schema, cardinality: undefined }),
            refetchType: 'none',
          })
        ),
      ]),
    [queryClient]
  )
}

export const usePortalOverview = () => {
  const query = useQuery(getCustomerPortalOverview)
  const branding = useMemo(() => brandingFromOverview(query.data?.overview), [query.data])
  return { ...query, overview: query.data?.overview, branding, refetch: query.refetch }
}

export const useSelfService = () => usePortalOverview().overview?.selfService ?? false

type ActionOf<T> = Exclude<keyof T, '$typeName' | '$unknown'>
export type SubscriptionAction = ActionOf<PortalActions>
export type AccountAction = ActionOf<AccountActions>

const effectiveAccess = (access: PortalAccess | undefined): PortalAccess =>
  access === undefined || access === PortalAccess.UNSPECIFIED ? PortalAccess.ALLOWED : access

/** What the customer may do with this subscription, as its portal policy decides. */
export const useSubscriptionAccess = (subscription: SubscriptionDetails | undefined) => {
  const permissions = subscription?.permissions
  return useCallback(
    (action: SubscriptionAction) => effectiveAccess(permissions?.[action]),
    [permissions]
  )
}

/** What the customer may do with their account (payment methods, billing details, credit). */
export const useAccountAccess = () => {
  const permissions = usePortalOverview().overview?.permissions
  return useCallback(
    (action: AccountAction) => effectiveAccess(permissions?.[action]),
    [permissions]
  )
}

/** The plans a change may move to: one ranked above the current is an upgrade, below a downgrade. */
export const plansOffered = (
  plans: AvailablePlan[],
  access: (action: SubscriptionAction) => PortalAccess
) => {
  const currentRank = plans.find(p => p.isCurrent)?.selfServiceRank
  return plans.filter(
    p =>
      p.isCurrent ||
      currentRank === undefined ||
      !(
        (p.selfServiceRank > currentRank && access('upgrade') === PortalAccess.HIDDEN) ||
        (p.selfServiceRank < currentRank && access('downgrade') === PortalAccess.HIDDEN)
      )
  )
}

export const useInvoices = (page: number, perPage = 8) =>
  useQuery(listInvoices, { pagination: { page, perPage } })

export const useLicenses = () => useQuery(listLicenses, {}, { retry: false })

// Outside the portal shell (embedded widgets) no credit surface renders, so nothing is fetched.
export const useInPortalShell = () => !!useContext(PortalNavContext)

export const useCreditOverview = () =>
  useQuery(getCreditOverview, {}, { enabled: useInPortalShell() })

export const useUsageLimits = () => useQuery(listUsageLimits, {}, { enabled: useInPortalShell() })

export const useWalletLedger = (walletId: string | undefined, page: number, perPage = 10) => {
  const inPortalShell = useInPortalShell()
  return useQuery(
    listLedger,
    { walletId: walletId ?? '', pagination: { page, perPage } },
    { enabled: inPortalShell && !!walletId }
  )
}

/** The levels picked for a plan change, as its requests carry them. */
const levelChoices = (levels: Record<string, bigint> = {}) =>
  Object.entries(levels).map(([componentId, included]) => ({ componentId, included }))

/**
 * Everything the subscription-detail screen and change-plan modal need:
 * details, available plans, a live proration preview, add-ons, the upcoming
 * invoice, and the three mutating actions with checkout-redirect handling.
 */
export const useSubscription = (
  subscriptionId: string,
  opts: {
    selectedPlanVersionId?: string
    /** The option to move to, by id; unset: the subscription's when the plan has it. */
    selectedOption?: string
    /** The level picked per usage-levels charge of the plan moved to, by its component id. */
    selectedLevels?: Record<string, bigint>
    loadPlans?: boolean
  } = {}
) => {
  const token = usePortalToken()

  const details = useQuery(getSubscriptionDetails, { subscriptionId })
  const plans = useQuery(listAvailablePlans, { subscriptionId }, { enabled: !!opts.loadPlans })
  const preview = useQuery(
    previewPlanChange,
    {
      subscriptionId,
      newPlanVersionId: opts.selectedPlanVersionId ?? '',
      option: opts.selectedOption,
      levels: levelChoices(opts.selectedLevels),
    },
    { enabled: !!opts.selectedPlanVersionId }
  )
  const addOns = useQuery(listAvailableAddOns, { subscriptionId })
  const adjustable = useQuery(listAdjustableComponents, { subscriptionId })
  const upcoming = useQuery(
    getUpcomingInvoice,
    { subscriptionId },
    { enabled: !!details.data?.subscription }
  )

  const confirmMutation = useMutation(confirmPlanChange)
  const purchaseMutation = useMutation(purchaseAddOn)
  const cancelMutation = useMutation(cancelScheduledEvent)
  const cancelSubMutation = useMutation(cancelSubscription)
  const addOnQtyMutation = useMutation(updateAddOnQuantity)
  const seatsMutation = useMutation(updateSeats)
  const levelMutation = useMutation(changeLevel)

  const invalidatePortal = useInvalidatePortal()

  const goToCheckout = useCallback((checkoutToken: string) => {
    window.location.href = portalCheckoutHref(checkoutToken, window.location.href)
  }, [])

  /** Confirm a plan change. Redirects to checkout when payment is required. */
  const confirmPlan = useCallback(
    async (newPlanVersionId: string, option?: string, levels?: Record<string, bigint>) => {
      const res = await confirmMutation.mutateAsync({
        subscriptionId,
        newPlanVersionId,
        option,
        levels: levelChoices(levels),
      })
      if (res.status === PlanChangeStatus.PLAN_CHANGE_CHECKOUT_REQUIRED && res.checkoutToken) {
        goToCheckout(res.checkoutToken)
        return { redirected: true as const, res }
      }
      await invalidatePortal()
      return { redirected: false as const, res }
    },
    [confirmMutation, subscriptionId, goToCheckout, invalidatePortal]
  )

  /** Purchase an add-on. Redirects to checkout when payment is required. */
  const purchase = useCallback(
    async (addOnId: string) => {
      const res = await purchaseMutation.mutateAsync({ subscriptionId, addOnId })
      if (
        res.status === AddOnPurchaseStatus.ADDON_PURCHASE_CHECKOUT_REQUIRED &&
        res.checkoutToken
      ) {
        goToCheckout(res.checkoutToken)
        return { redirected: true as const, res }
      }
      await invalidatePortal()
      return { redirected: false as const, res }
    },
    [purchaseMutation, subscriptionId, goToCheckout, invalidatePortal]
  )

  const cancelScheduled = useCallback(
    async (eventId: string) => {
      await cancelMutation.mutateAsync({ subscriptionId, eventId })
      await invalidatePortal()
    },
    [cancelMutation, subscriptionId, invalidatePortal]
  )

  /**
   * Set an add-on's quantity (0 = remove). Increases apply immediately
   * (prorated); decreases/removals are scheduled for period end. Redirects to
   * checkout only when the backend requires upfront payment.
   */
  const setAddOnQuantity = useCallback(
    async (addOnId: string, quantity: number) => {
      const res = await addOnQtyMutation.mutateAsync({ subscriptionId, addOnId, quantity })
      if (res.status === AdjustmentStatus.ADJUSTMENT_CHECKOUT_REQUIRED && res.checkoutToken) {
        goToCheckout(res.checkoutToken)
        return { redirected: true as const, res }
      }
      await invalidatePortal()
      return { redirected: false as const, res }
    },
    [addOnQtyMutation, subscriptionId, goToCheckout, invalidatePortal]
  )

  /** Set a seat charge to a target quantity: a plan charge, or an add-on's (`addOnId`). */
  const setSeats = useCallback(
    async (componentId: string, quantity: number, addOnId?: string) => {
      const res = await seatsMutation.mutateAsync({
        subscriptionId,
        componentId,
        quantity,
        addOnId: addOnId || undefined,
      })
      if (res.status === AdjustmentStatus.ADJUSTMENT_CHECKOUT_REQUIRED && res.checkoutToken) {
        goToCheckout(res.checkoutToken)
        return { redirected: true as const, res }
      }
      await invalidatePortal()
      return { redirected: false as const, res }
    },
    [seatsMutation, subscriptionId, goToCheckout, invalidatePortal]
  )

  /**
   * Move a usage-levels charge to another level of its plan: a higher one applies now, billed
   * prorated; a lower one at the end of the period.
   */
  const setLevel = useCallback(
    async (componentId: string, priceId: string) => {
      const res = await levelMutation.mutateAsync({ subscriptionId, componentId, priceId })
      await invalidatePortal()
      return res
    },
    [levelMutation, subscriptionId, invalidatePortal]
  )

  /** Cancel the subscription (end-of-period by default, or immediately). */
  const cancelSub = useCallback(
    async (opts: { immediate?: boolean; reason?: string } = {}) => {
      const res = await cancelSubMutation.mutateAsync({
        subscriptionId,
        immediate: opts.immediate ?? false,
        reason: opts.reason,
      })
      await invalidatePortal()
      return res
    },
    [cancelSubMutation, subscriptionId, invalidatePortal]
  )

  return {
    token,
    details,
    subscription: details.data?.subscription,
    plans,
    preview: preview.data?.preview,
    previewPlanName: preview.data?.newPlanName,
    /** The usage-levels charges of the plan moved to that offer a choice of level. */
    previewLevels: preview.data?.levels ?? [],
    isPreviewLoading: preview.isFetching,
    previewError: preview.error,
    addOns: addOns.data?.addOns ?? [],
    adjustableComponents: adjustable.data?.components ?? [],
    canSelfServe: adjustable.data?.canSelfServe ?? false,
    canChangeLevel: adjustable.data?.canChangeLevel ?? false,
    /** Increases apply now; their invoice follows once the team has checked it. */
    invoicesReviewed: adjustable.data?.invoicesReviewed ?? false,
    allowDowngrade: adjustable.data?.allowDowngrade ?? true,
    levelDowngrade: adjustable.data?.levelDowngrade ?? false,
    upcomingInvoice: upcoming.data?.invoice,
    isUpcomingLoading: upcoming.isLoading,
    isUpcomingError: upcoming.isError,
    invalidatePortal,
    setAddOnQuantity,
    addOnQtyPending: addOnQtyMutation.isPending,
    setSeats,
    seatsPending: seatsMutation.isPending,
    setLevel,
    levelPending: levelMutation.isPending,
    confirmPlan,
    confirmPending: confirmMutation.isPending,
    purchase,
    purchasePending: purchaseMutation.isPending,
    cancelScheduled,
    cancelPending: cancelMutation.isPending,
    cancelSub,
    cancelSubPending: cancelSubMutation.isPending,
  }
}
