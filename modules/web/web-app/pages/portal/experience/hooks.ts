import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import { useQueryClient } from '@tanstack/react-query'
import { useCallback, useContext, useMemo } from 'react'

import { slotItems } from '@/edition'
import { managesCustomerPortal, pagePortalToken } from '@/features/auth/portalToken'
import { refetchWhileStale } from '@/features/credit/walletStatus'
import { useQuery } from '@/lib/connectrpc'
import { PortalAccess } from '@/rpc/api/selfserve/v1/policy_pb'
import {
  getCustomerPortalOverview,
  listInvoices,
  listLicenses,
  listUsageLimits,
} from '@/rpc/portal/customer/v1/customer-PortalCustomerService_connectquery'
import {
  cancelScheduledEvent,
  cancelSubscription,
  getSubscriptionDetails,
  getUpcomingInvoice,
  listAdjustableComponents,
} from '@/rpc/portal/subscription/v1/subscription-PortalSubscriptionService_connectquery'
import {
  getBalances,
  getCreditOverview,
  listLedger,
} from '@/rpc/portal/wallets/v1/wallets-PortalWalletsService_connectquery'

import { PortalNavContext } from './context'
import { PortalBranding, PortalRoundness, PortalThemeMode } from './theme'

import type { AccountActions, PortalActions } from '@/rpc/api/selfserve/v1/policy_pb'
import type { CustomerPortalOverview } from '@/rpc/portal/customer/v1/models_pb'
import type { SubscriptionDetails } from '@/rpc/portal/subscription/v1/subscription_pb'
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

/** Map the invoicing-entity fields on the overview to portal branding. */
export const brandingFromOverview = (overview?: CustomerPortalOverview): PortalBranding => ({
  companyName: overview?.invoicingEntityName,
  logoUrl: overview?.invoicingEntityLogoUrl,
  accent: overview?.invoicingEntityBrandColor,
  theme: asThemeMode(overview?.invoicingEntityThemeMode),
  roundness: asRoundness(overview?.invoicingEntityRoundness),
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
  listAdjustableComponents,
  getUpcomingInvoice,
  getBalances,
  getCreditOverview,
  listLedger,
  listUsageLimits,
]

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
        ...slotItems('portal.previews').map(schema =>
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

export const useInvoices = (page: number, perPage = 8) =>
  useQuery(listInvoices, { pagination: { page, perPage } })

export const useLicenses = () => useQuery(listLicenses, {}, { retry: false })

// Outside the portal shell (embedded widgets) no credit surface renders, so nothing is fetched.
export const useInPortalShell = () => !!useContext(PortalNavContext)

export const useCreditOverview = () =>
  useQuery(
    getCreditOverview,
    {},
    {
      enabled: useInPortalShell(),
      refetchInterval: query =>
        refetchWhileStale(!!query.state.data?.wallets.some(({ wallet }) => wallet?.liveStale)),
    }
  )

export const useUsageLimits = () => useQuery(listUsageLimits, {}, { enabled: useInPortalShell() })

export const useWalletLedger = (walletId: string | undefined, page: number, perPage = 10) => {
  const inPortalShell = useInPortalShell()
  return useQuery(
    listLedger,
    { walletId: walletId ?? '', pagination: { page, perPage } },
    { enabled: inPortalShell && !!walletId }
  )
}

/** A subscription's details and upcoming invoice, and the actions on it with their state. */
export const useSubscription = (subscriptionId: string) => {
  const token = usePortalToken()

  const details = useQuery(getSubscriptionDetails, { subscriptionId })
  const upcoming = useQuery(
    getUpcomingInvoice,
    { subscriptionId },
    { enabled: !!details.data?.subscription }
  )

  const cancelMutation = useMutation(cancelScheduledEvent)
  const cancelSubMutation = useMutation(cancelSubscription)

  const invalidatePortal = useInvalidatePortal()

  const cancelScheduled = useCallback(
    async (eventId: string) => {
      await cancelMutation.mutateAsync({ subscriptionId, eventId })
      await invalidatePortal()
    },
    [cancelMutation, subscriptionId, invalidatePortal]
  )

  /** Cancel the subscription at the end of its billing period. */
  const cancelSub = useCallback(
    async (opts: { reason?: string } = {}) => {
      const res = await cancelSubMutation.mutateAsync({
        subscriptionId,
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
    upcomingInvoice: upcoming.data?.invoice,
    isUpcomingLoading: upcoming.isLoading,
    isUpcomingError: upcoming.isError,
    invalidatePortal,
    cancelScheduled,
    cancelPending: cancelMutation.isPending,
    cancelSub,
    cancelSubPending: cancelSubMutation.isPending,
  }
}
