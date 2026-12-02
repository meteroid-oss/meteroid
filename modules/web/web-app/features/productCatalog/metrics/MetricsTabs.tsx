import { SlotSectionTabs } from '@/components/layouts'

import type { SectionTab } from '@/edition/types'

const TABS: SectionTab[] = [{ label: 'Metrics', path: 'metrics' }]

/** Metrics, then the tabs modules add (`metrics.tabs`), each its own page. */
export const MetricsTabs = () => <SlotSectionTabs name="metrics.tabs" tabs={TABS} />
