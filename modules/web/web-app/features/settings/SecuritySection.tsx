import { slotItems } from '@/edition'
import {
  bySubTabOrder,
  SettingsSubTabs,
  useVisibleSubTabs,
} from '@/features/settings/components/SettingsSubTabs'
import { PoliciesTab } from '@/features/settings/tabs/PoliciesTab'

import type { SettingsSubTab } from '@/edition/types'

const coreTabs: SettingsSubTab[] = [
  {
    value: 'policies',
    label: 'Two-factor authentication',
    order: 10,
    useVisible: () => true,
    Content: PoliciesTab,
  },
]

let allTabs: SettingsSubTab[] | undefined

// Fixed once built, so each render calls the same hooks in the same order.
const securityTabs = () =>
  (allTabs ??= [...coreTabs, ...slotItems('securitySettings.tabs')].sort(bySubTabOrder))

// Bundles the account/organization security surfaces under one nav entry:
// personal & org MFA (Policies), SSO, custom roles, and the two audit trails.
export const SecuritySection = () => (
  <SettingsSubTabs param="sec" tabs={useVisibleSubTabs(securityTabs())} />
)
