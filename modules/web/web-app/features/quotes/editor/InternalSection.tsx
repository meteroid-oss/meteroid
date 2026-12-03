import { Input, TextareaFormField, cn } from '@md/ui'
import { EyeOff } from 'lucide-react'
import { useFormContext } from 'react-hook-form'

import { CustomPropertiesFields } from '@/features/customproperties/CustomPropertiesFields'
import { IslandLabel, SettingsRow } from '@/features/pricing/lines/Island'
import { CONTAINER } from '@/features/pricing/lines/editorStyles'
import { PlanLockChip } from '@/features/settings/components/PlanLockChip'
import { CustomPropertyEntityType } from '@/rpc/api/customproperties/v1/models_pb'

import type { QuoteFormValues } from '@/features/quotes/editor/quoteFormSchema'
import type { QuoteV2State } from '@/features/quotes/editor/quoteV2'
import type { GateState } from '@/hooks/useEntitlement'
import type { Dispatch, SetStateAction } from 'react'

interface InternalSectionProps {
  hubspotDealId: string
  setV2: Dispatch<SetStateAction<QuoteV2State>>
  allowHubspot: GateState
}

export const InternalSection = ({ hubspotDealId, setV2, allowHubspot }: InternalSectionProps) => {
  const { control } = useFormContext<QuoteFormValues>()

  return (
    // A block of the Send step: its grey label, then its settings in a container.
    <div id="quote-internal" className="flex scroll-mt-[4.5rem] flex-col gap-1.5">
      <IslandLabel>
        <span className="flex items-center gap-1.5">
          Internal
          <EyeOff className="size-3.5" aria-hidden />
          <span>· not shown to the customer</span>
        </span>
      </IslandLabel>
      <div className={cn(CONTAINER, 'px-3.5')}>
        <div className="[&>div+div]:border-t-[0.5px] [&>div+div]:border-foreground/[0.08] [&>div]:py-[13px]">
          {allowHubspot !== 'hidden' && (
            <SettingsRow
              label={
                <span className="flex items-center gap-2">
                  HubSpot deal
                  {allowHubspot === 'locked' && <PlanLockChip />}
                </span>
              }
              hint="Its ID or link: the quote follows the deal."
              htmlFor="quoteHubspotDeal"
            >
              <Input
                id="quoteHubspotDeal"
                value={hubspotDealId}
                disabled={allowHubspot !== 'open'}
                onChange={e => setV2(prev => ({ ...prev, hubspotDealId: e.target.value }))}
                placeholder="https://app.hubspot.com/…"
              />
            </SettingsRow>
          )}
          <SettingsRow label="Internal notes" htmlFor="internal_notes" stacked>
            <TextareaFormField
              name="internal_notes"
              label=""
              control={control}
              placeholder="Notes for your team"
              rows={3}
            />
          </SettingsRow>
          <div className="empty:hidden">
            <CustomPropertiesFields
              control={control}
              entityType={CustomPropertyEntityType.QUOTE}
              title={null}
            />
          </div>
        </div>
      </div>
    </div>
  )
}
