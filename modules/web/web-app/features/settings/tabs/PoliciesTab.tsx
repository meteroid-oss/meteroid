import { Slot } from '@/edition'
import { MfaSettings } from '@/features/profile/MfaSettings'
import { PasskeySettings } from '@/features/profile/PasskeySettings'

export const PoliciesTab = () => (
  <div className="flex max-w-3xl flex-col gap-6">
    <MfaSettings />
    <PasskeySettings />
    <Slot name="securitySettings.policies" />
  </div>
)
