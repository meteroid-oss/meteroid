import { DialogFooter } from '@md/ui'
import { ReactNode } from 'react'

/** Footer of every connect-wizard step: the step's actions, right-aligned, as a dialog footer. */
export const WizardFooter = ({ children }: { children: ReactNode }) => (
  <DialogFooter>{children}</DialogFooter>
)
