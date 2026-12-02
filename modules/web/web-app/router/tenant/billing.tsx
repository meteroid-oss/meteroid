import { RouteObject } from 'react-router'

import { LegacyRedirect } from '@/components/LegacyRedirect'
import { StandardOnly } from '@/components/StandardOnly'
import { RenewalsPage } from '@/features/subscriptions/renewals/RenewalsPage'
import { BillingOutlet } from '@/pages/tenants/billing'
import { CreditNote, CreditNotes } from '@/pages/tenants/creditnote'
import { Invoice, Invoices } from '@/pages/tenants/invoice'
import { InvoiceCreate } from '@/pages/tenants/invoice/invoiceCreate'
import { EditQuote, NewQuote, Quote, Quotes } from '@/pages/tenants/quotes'
import { Subscriptions } from '@/pages/tenants/subscription'
import { AmendSubscriptionWizard } from '@/pages/tenants/subscription/amend/AmendSubscriptionWizard'
import { ChangePlanWizard } from '@/pages/tenants/subscription/changePlan/ChangePlanWizard'
import { Subscription } from '@/pages/tenants/subscription/subscription'
import { SubscriptionCreate } from '@/pages/tenants/subscription/subscriptionCreate'

export const billingRoutes: RouteObject = {
  element: <BillingOutlet />,
  children: [
    {
      path: 'invoices',
      children: [
        { index: true, element: <Invoices />, handle: { title: 'Invoices' } },
        { path: ':invoiceId', element: <Invoice />, handle: { title: 'Invoice' } },
        {
          element: <StandardOnly />,
          children: [
            { path: 'create', element: <InvoiceCreate />, handle: { title: 'New invoice' } },
            {
              // A tab of Invoices; static, it ranks before `:invoiceId`.
              path: 'credit-notes',
              children: [
                { index: true, element: <CreditNotes />, handle: { title: 'Credit notes' } },
                {
                  path: ':creditNoteId',
                  element: <CreditNote />,
                  handle: { title: 'Credit note' },
                },
              ],
            },
          ],
        },
      ],
    },
    {
      path: 'subscriptions',
      children: [
        { index: true, element: <Subscriptions />, handle: { title: 'Subscriptions' } },
        { path: 'renewals', element: <RenewalsPage />, handle: { title: 'Renewals' } },
        { path: ':subscriptionId', element: <Subscription />, handle: { title: 'Subscription' } },
        {
          element: <StandardOnly />,
          children: [
            {
              path: 'create',
              element: <SubscriptionCreate />,
              handle: { title: 'New subscription' },
            },
            {
              path: ':subscriptionId/change-plan',
              element: <ChangePlanWizard />,
              handle: { title: 'Change plan' },
            },
            {
              path: ':subscriptionId/amend',
              element: <AmendSubscriptionWizard />,
              handle: { title: 'Amend subscription' },
            },
          ],
        },
      ],
    },
    {
      element: <StandardOnly />,
      children: [
        {
          path: 'quotes',
          children: [
            { index: true, element: <Quotes />, handle: { title: 'Quotes' } },
            { path: 'create', element: <NewQuote />, handle: { title: 'New quote' } },
            { path: ':quoteId', element: <Quote />, handle: { title: 'Quote' } },
            { path: ':quoteId/edit', element: <EditQuote />, handle: { title: 'Edit quote' } },
          ],
        },
      ],
    },
    // Moved under their section: older links keep working.
    { path: 'credit-notes/*', element: <LegacyRedirect to="invoices/credit-notes" /> },
    { path: 'wallets', element: <LegacyRedirect to="customers/wallets" /> },
  ],
}
