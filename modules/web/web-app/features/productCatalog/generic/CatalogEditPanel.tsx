import {
  Button,
  Form,
  SidePanel,
  SidePanelBody,
  SidePanelCancel,
  SidePanelFooter,
  SidePanelHeader,
  SidePanelSize,
} from '@md/ui'
import { z } from 'zod'

import { Methods } from '@/hooks/useZodForm'

export interface CatalogEditPanelProps<T extends z.ZodTypeAny> {
  title: string
  description?: string
  /** The primary action, verb + object: "Create product". */
  submitLabel: string
  visible: boolean
  methods: Methods<T>
  closePanel: () => void
  onSubmit: (values: z.infer<T>) => Promise<void>
  size?: SidePanelSize
  /** Changes kept outside the form (e.g. a picked icon): closing asks first. */
  dirty?: boolean
  children?: React.ReactNode
}

/** A short catalog form in the side panel: closes and starts afresh once saved. */
export function CatalogEditPanel<T extends z.ZodTypeAny>({
  visible,
  closePanel,
  title,
  description,
  submitLabel,
  methods,
  onSubmit,
  size = 'sm',
  dirty = false,
  children,
}: CatalogEditPanelProps<T>) {
  // Closing (asked first by the panel when there are changes) starts the next one afresh.
  const close = () => {
    methods.reset()
    closePanel()
  }

  return (
    <SidePanel
      open={visible}
      onOpenChange={open => !open && close()}
      size={size}
      dirty={dirty || methods.formState.isDirty}
    >
      <Form {...methods}>
        <form
          onSubmit={methods.handleSubmit(async values => {
            await onSubmit(values)
            close()
          })}
          className="flex min-h-0 w-full flex-1 flex-col"
        >
          <SidePanelHeader title={title} description={description} />
          <SidePanelBody className="pt-4">{children}</SidePanelBody>
          <SidePanelFooter>
            <SidePanelCancel />
            <Button
              variant="primary"
              size="sm"
              type="submit"
              data-panel-primary
              disabled={methods.formState.isSubmitting}
            >
              {submitLabel}
            </Button>
          </SidePanelFooter>
        </form>
      </Form>
    </SidePanel>
  )
}
