import { Button } from '@md/ui'

import { usePageTitleOverride } from '@/hooks/usePageTitle'

export const NotFound = () => {
  usePageTitleOverride('Page not found')
  return (
    <div className="flex w-full flex-col items-center justify-center gap-2">
      <div className="text-sm font-medium">Page not found</div>
      <p className="text-sm text-muted-foreground">This page does not exist.</p>
      <Button onClick={() => window.history.back()} size="sm" variant="secondary">
        Back
      </Button>
    </div>
  )
}
