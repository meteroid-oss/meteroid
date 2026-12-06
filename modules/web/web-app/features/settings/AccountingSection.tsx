import { slotItems } from '@/edition'
import {
  bySubTabOrder,
  SettingsSubTabs,
  useVisibleSubTabs,
} from '@/features/settings/components/SettingsSubTabs'

import type { SettingsSubTab } from '@/edition/types'

let allTabs: SettingsSubTab[] | undefined

// Fixed once built, so each render calls the same hooks in the same order.
const accountingTabs = () => (allTabs ??= slotItems('accountingSettings.tabs').sort(bySubTabOrder))

/** The accounting setups the modules add (the general ledger, DATEV); none in the open edition. */
export const useAccountingTabs = () => useVisibleSubTabs(accountingTabs())

export const AccountingSection = () => (
  <SettingsSubTabs param="accounting" tabs={useAccountingTabs()} />
)
