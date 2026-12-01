import { Link } from 'react-router'

import { hasSlot, Slot } from '@/edition'
import { PortalCreditSettings } from '@/features/settings/components/PortalCreditSettings'
import { SettingsSection } from '@/features/settings/components/SettingsSection'

/** What customers see and may do in the customer portal, in one place. */
export const CustomerPortalTab = () => {
  const modules = hasSlot('portalSettings.sections')
  return (
    <div className="flex max-w-3xl flex-col gap-6">
      <Slot name="portalSettings.sections" />
      <PortalCreditSettings divided={modules} />
      <SettingsSection
        title="Appearance"
        description={
          <>
            The portal&apos;s logo, colors and theme are those of your{' '}
            <Link to="../branding" relative="path" className="underline">
              branding
            </Link>
            , shared with invoices and emails.
          </>
        }
      />
    </div>
  )
}
