import { SidePanel, SidePanelHeader } from '@md/ui'
import { useState, type ReactNode } from 'react'

import { PlanPricingPageForm } from '@/features/plans/pricingpage/PlanPricingPageForm'

/**
 * A plan's card on the pricing page, in a medium side panel: the one panel opened from the
 * pricing page preview and from the plan's "More for this plan".
 */
export const PlanPricingPageSheet = ({
  planId,
  planName,
  planVersionId,
  readOnly,
  notice,
  onClose,
}: {
  planId: string
  planName: string
  planVersionId?: string
  readOnly?: boolean
  /** A line above the fields, e.g. why the card isn't shown yet. */
  notice?: ReactNode
  onClose: () => void
}) => {
  const [dirty, setDirty] = useState(false)
  return (
    <SidePanel open onOpenChange={open => !open && onClose()} size="md" dirty={dirty}>
      <SidePanelHeader
        title={`${planName} on the pricing page`}
        description="Marketing copy, not billing: editing it never makes a new plan version."
      />
      <PlanPricingPageForm
        planId={planId}
        planVersionId={planVersionId}
        readOnly={readOnly}
        layout="panel"
        notice={notice}
        onCancel={onClose}
        onSaved={onClose}
        onDraftChange={draft => setDirty(draft !== undefined)}
      />
    </SidePanel>
  )
}
