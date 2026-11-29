import { EditorSection } from '@/features/quotes/editor/EditorSection'
import { SubscribedFor } from '@/features/subscriptions/SubscribedFor'

import type { ComponentProps } from 'react'

/** Which of the customer's resources the subscription is for: a section of the form. */
export const SubscribedForBlock = (props: ComponentProps<typeof SubscribedFor>) => (
  <EditorSection id="quote-subscribed-for" title="Subscribed for">
    <SubscribedFor {...props} />
  </EditorSection>
)
