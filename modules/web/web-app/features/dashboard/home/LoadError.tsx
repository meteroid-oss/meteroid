import { Button, cn } from '@md/ui'
import { RotateCwIcon } from 'lucide-react'

export const LoadError = ({ onRetry, className }: { onRetry: () => void; className?: string }) => (
  <div className={cn('flex items-center gap-3 text-[13px]', className)}>
    <span className="text-destructive">Couldn&apos;t load</span>
    <Button variant="ghost" size="sm" hasIcon onClick={onRetry}>
      <RotateCwIcon className="size-3.5" />
      Try again
    </Button>
  </div>
)
