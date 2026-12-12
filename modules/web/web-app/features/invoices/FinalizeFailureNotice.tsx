import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@md/ui'
import { formatDistanceToNowStrict } from 'date-fns'
import { ChevronDown } from 'lucide-react'

import { Band } from '@/features/subscriptions/SubscriptionAttention'
import {
  InvoiceFinalizeFailure,
  InvoiceFinalizeFailureReason,
} from '@/rpc/api/invoices/v1/models_pb'

const finalizeFailureReasonLabel: Record<InvoiceFinalizeFailureReason, string> = {
  [InvoiceFinalizeFailureReason.OTHER]: 'Issuing failed',
  [InvoiceFinalizeFailureReason.USAGE]: 'Usage could not be computed',
  [InvoiceFinalizeFailureReason.TAX]: 'Tax could not be computed',
  [InvoiceFinalizeFailureReason.CREDIT]: 'Credit could not be applied',
  [InvoiceFinalizeFailureReason.UNRATED]: 'Usage without a rate',
}

export const FinalizeFailureNotice = ({ failure }: { failure: InvoiceFinalizeFailure }) => (
  <Band
    variant="destructive"
    title="Couldn't be issued"
    meta={`· ${finalizeFailureReasonLabel[failure.reason]}`}
  >
    <span className="text-muted-foreground">
      Last attempt {formatDistanceToNowStrict(new Date(failure.lastFailedAt), { addSuffix: true })}{' '}
      · {failure.attempts} {failure.attempts === 1 ? 'attempt' : 'attempts'}
    </span>
    <Collapsible>
      <CollapsibleTrigger className="group mt-1 flex items-center gap-1 text-[12px] text-muted-foreground hover:text-foreground">
        Error
        <ChevronDown
          size={12}
          className="transition-transform group-data-[state=open]:rotate-180"
        />
      </CollapsibleTrigger>
      <CollapsibleContent className="mt-1.5 rounded-md bg-muted/40 px-3 py-2">
        <pre className="whitespace-pre-wrap break-words font-mono text-[11px] text-muted-foreground">
          {failure.error}
        </pre>
      </CollapsibleContent>
    </Collapsible>
  </Band>
)
