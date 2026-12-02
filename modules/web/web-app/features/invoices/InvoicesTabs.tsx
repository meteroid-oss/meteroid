import { SectionTabs } from '@/components/layouts'
import { useIsExpressOrganization } from '@/hooks/useIsExpressOrganization'

import type { SectionTab } from '@/edition/types'

const useCreditNotesVisible = () => !useIsExpressOrganization()

const TABS: SectionTab[] = [
  { label: 'Invoices', path: 'invoices' },
  { label: 'Credit notes', path: 'invoices/credit-notes', useVisible: useCreditNotesVisible },
]

/** Invoices and Credit notes, each its own page. */
export const InvoicesTabs = () => <SectionTabs tabs={TABS} />
