import { slotItems } from '@/edition'
import { InvoicingEntitySelect } from '@/features/settings/components/InvoicingEntitySelect'
import { SettingsSection } from '@/features/settings/components/SettingsSection'

import { DeliveryView } from './DeliveryView'
import { PaymentRemindersSwitch } from './PaymentRemindersSwitch'

const DefaultTab = () => (
  <div className="flex flex-col gap-6">
    <DeliveryView />
    <SettingsSection
      title="Customer emails"
      description="Your customers receive every default email, sent in your entity's legal name."
      action={<InvoicingEntitySelect />}
    >
      <PaymentRemindersSwitch />
    </SettingsSection>
  </div>
)

export const CustomerEmailsTab = () => {
  const Tab = slotItems('customerEmailsSettings.tab')[0]
  return Tab ? <Tab defaultTab={<DefaultTab />} /> : <DefaultTab />
}
