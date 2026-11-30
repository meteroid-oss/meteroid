import { Button } from '@md/ui'
import { ReactNode } from 'react'
import { useNavigate } from 'react-router'

import { useBasePath } from '@/hooks/useBasePath'

/**
 * The end of a step: Cancel on the left (back to the subscriptions), the step's way back and
 * forward on the right, under a 0.5px rule. It stays at the bottom of the window until reached.
 */
export const StepActions = ({
  onBack,
  children,
}: {
  /** The previous step; omitted on the first. */
  onBack?: () => void
  /** The step's primary action: Next, or Create. */
  children: ReactNode
}) => {
  const navigate = useNavigate()
  const basePath = useBasePath()

  return (
    // Sticky: on screen at the bottom of the window until the page scrolls down to its own place.
    <div className="sticky bottom-0 z-20 mt-10 flex items-center justify-between gap-2 border-t-[0.5px] border-foreground/[0.102] bg-card-table py-4">
      <Button
        type="button"
        variant="secondary"
        size="sm"
        onClick={() => navigate(`${basePath}/subscriptions`)}
      >
        Cancel
      </Button>
      <div className="flex items-center gap-2">
        {onBack && (
          <Button type="button" variant="secondary" size="sm" onClick={onBack}>
            Back
          </Button>
        )}
        {children}
      </div>
    </div>
  )
}
