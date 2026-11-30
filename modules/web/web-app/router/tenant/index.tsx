import { SidebarProvider } from '@ui/components'
import { Navigate, RouteObject } from 'react-router'

import { StandardOnly } from '@/components/StandardOnly'
import { SectionLanding, TenantLayoutOutlet } from '@/components/layouts'
import { editionTenantRoutes } from '@/edition'
import { NotFound } from '@/features/NotFound'
import { ApiKeysPage, WebhooksPage } from '@/features/developers/DeveloperPages'
import { ManageConnectorModal } from '@/features/payments/ManageConnectorModal'
import { PaymentProviderConnectModal } from '@/features/payments/PaymentProviderConnectModal'
import { UpdateCredentialsModal } from '@/features/payments/UpdateCredentialsModal'
import { EditHubspotIntegrationModal } from '@/features/settings/integrations/EditHubspotIntegrationModal'
import { EditPennylaneIntegrationModal } from '@/features/settings/integrations/EditPennylaneIntegrationModal'
import { HubspotIntegrationModal } from '@/features/settings/integrations/HubspotIntegration'
import { PennylaneIntegrationModal } from '@/features/settings/integrations/PennylaneIntegration'
import { UserSettings } from '@/pages/profile/userSettings'
import { BatchJobPage } from '@/pages/tenants/batchjob'
import { DashboardPage as Dashboard } from '@/pages/tenants/dashboard'
import { EventsPage } from '@/pages/tenants/events'
import { HelpPage } from '@/pages/tenants/help'
import { SettingsIndexRedirect, TenantSettings } from '@/pages/tenants/settings'
import { billingRoutes } from 'router/tenant/billing'
import { productCatalogRoutes } from 'router/tenant/catalog'
import { customersRoutes } from 'router/tenant/customers'
import { PlanVersionRedirect } from 'router/tenant/planVersionRedirect'

export const tenantRoutes: RouteObject = {
  path: ':tenantSlug',
  element: (
    // `--env-banner-height`: room for the environment bar while it shows (EnvironmentBanner).
    <SidebarProvider className="mt-canvas [--env-banner-height:0px] has-[[data-env-banner=bar]]:[--env-banner-height:42px] has-[[data-env-banner=slim]]:[--env-banner-height:30px]">
      <TenantLayoutOutlet />
    </SidebarProvider>
  ),
  children: [
    {
      index: true,
      element: <Dashboard />,
      handle: { title: 'Dashboard' },
    },
    {
      path: 'settings',
      handle: { title: 'Settings', overlay: true },
      children: [
        { index: true, element: <SettingsIndexRedirect /> },
        {
          path: ':tab',
          element: <TenantSettings />,
          children: [
            // Moved tabs' subpages, redirected with their tab (see MOVED_TABS).
            { path: 'endpoints/:endpointId' },
            { path: 'catalog' },
            {
              path: 'connect-payment-provider/:providerKey',
              element: <PaymentProviderConnectModal />,
            },
            {
              path: 'manage-connector/:connectorId',
              element: <ManageConnectorModal />,
            },
            {
              path: 'manage-connector/:connectorId/credentials',
              element: <UpdateCredentialsModal />,
            },
            {
              path: 'connect-pennylane',
              element: <PennylaneIntegrationModal />,
            },
            {
              path: 'edit-pennylane-connection/:connectionId',
              element: <EditPennylaneIntegrationModal />,
            },
            {
              path: 'connect-hubspot',
              element: <HubspotIntegrationModal />,
            },
            {
              path: 'edit-hubspot-connection/:connectionId',
              element: <EditHubspotIntegrationModal />,
            },
          ],
        },
      ],
    },
    {
      path: 'help',
      element: <HelpPage />,
      handle: { title: 'Help' },
    },
    {
      path: 'account',
      element: <UserSettings />,
      handle: { title: 'Account' },
    },
    customersRoutes,
    billingRoutes,
    productCatalogRoutes,
    {
      path: 'finance',
      children: [{ index: true, element: <SectionLanding name="finance.tabs" /> }],
    },
    {
      path: 'developers',
      children: [
        { index: true, element: <Navigate to="../events" relative="path" replace /> },
        {
          path: 'webhooks',
          element: <WebhooksPage />,
          handle: { title: 'Webhooks' },
          // The page reads the URL and renders these in place.
          children: [{ path: 'endpoints/:endpointId' }, { path: 'catalog' }],
        },
        {
          path: 'api-keys',
          element: <ApiKeysPage />,
          handle: { title: 'API keys' },
        },
        {
          element: <StandardOnly />,
          children: [
            {
              path: 'batch-jobs/:batchJobId',
              element: <BatchJobPage />,
              handle: { title: 'Batch job' },
            },
          ],
        },
      ],
    },
    {
      element: <StandardOnly />,
      children: [
        {
          path: 'events',
          element: <EventsPage />,
          handle: { title: 'Events' },
        },
        {
          path: 'plan-version/:planVersionId',
          element: <PlanVersionRedirect />,
        },
      ],
    },
    ...editionTenantRoutes(),
    {
      path: '*',
      element: <NotFound />,
    },
  ],
}
