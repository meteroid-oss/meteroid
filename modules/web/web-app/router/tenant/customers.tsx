import { RouteObject } from 'react-router'

import { StandardOnly } from '@/components/StandardOnly'
import { TenantPageLayout } from '@/components/layouts'
import { FeatureRequestsPage } from '@/features/feature-requests/FeatureRequestsPage'
import { Customer, Customers } from '@/pages/tenants/customer'
import { Wallets } from '@/pages/tenants/wallets'

export const customersRoutes: RouteObject = {
  path: 'customers',
  children: [
    {
      index: true,
      element: <Customers />,
      handle: { title: 'Customers' },
    },
    {
      path: ':customerId',
      element: <Customer />,
      handle: { title: 'Customer' },
    },
    {
      // A tab of Customers; static, it ranks before `:customerId`.
      element: <StandardOnly />,
      children: [
        {
          path: 'wallets',
          element: (
            <TenantPageLayout>
              <Wallets />
            </TenantPageLayout>
          ),
          handle: { title: 'Wallets' },
        },
        // Beta, out of the tabs until its page is designed: a customer's requests show on its page.
        {
          path: 'feature-requests',
          element: (
            <TenantPageLayout>
              <FeatureRequestsPage />
            </TenantPageLayout>
          ),
          handle: { title: 'Feature requests' },
        },
      ],
    },
  ],
}
