import { InlineLink } from '@md/ui'
import { Link } from 'react-router'

import { hasSlot, Slot } from '@/edition'
import { PortalAccountSettings } from '@/features/settings/components/PortalAccountSettings'
import { SettingsSection } from '@/features/settings/components/SettingsSection'

/** What customers see and may do in the customer portal, in one place. */
export const CustomerPortalTab = () => {
  const modules = hasSlot('portalSettings.sections')
  return (
    <div className="flex max-w-3xl flex-col gap-6">
      <Slot name="portalSettings.sections" />
      <PortalAccountSettings divided={modules} />
      <SettingsSection
        title="Appearance"
        description={
          <>
            The portal&apos;s logo, colors and theme are those of your{' '}
            <InlineLink asChild>
              <Link to="../branding" relative="path">
                branding
              </Link>
            </InlineLink>
            , shared with invoices and emails.
          </>
        }
      />
    </div>
  )
}
