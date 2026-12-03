import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import {
  Button,
  CheckboxFormField,
  Form,
  InputFormField,
  SidePanel,
  SidePanelBody,
  SidePanelCancel,
  SidePanelFooter,
  SidePanelHeader,
  SidePanelSection,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'
import { z } from 'zod'

import { CountrySelect } from '@/components/CountrySelect'
import { addressesSchema } from '@/features/customers/cards/address/schema'
import { useZodForm } from '@/hooks/useZodForm'
import {
  getCustomerById,
  updateCustomer,
} from '@/rpc/api/customers/v1/customers-CustomersService_connectquery'
import { Customer } from '@/rpc/api/customers/v1/models_pb'

type Props = {
  visible: boolean
  onCancel: () => void
  customer: Customer
}

/** The customer's billing and shipping addresses, in a side panel. */
export const EditAddressModal = ({ customer, visible, onCancel }: Props) => {
  const queryClient = useQueryClient()
  const updateCustomerMutation = useMutation(updateCustomer, {
    onSuccess: () => {
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: getCustomerById,
          input: { id: customer.id },
          cardinality: 'finite',
        }),
      })
    },
  })

  const methods = useZodForm({
    mode: 'onChange',
    schema: addressesSchema,
    defaultValues: {
      billing_address: customer.billingAddress,
      shipping_address: {
        ...customer.shippingAddress,
        sameAsBilling: customer.shippingAddress?.sameAsBilling !== false,
      },
    },
  })
  const sameShippingAddress = methods.watch('shipping_address.sameAsBilling')

  // Closing (asked first by the panel when there are changes) drops the edits.
  const close = () => {
    methods.reset()
    onCancel()
  }

  const onSubmit = async (data: z.infer<typeof addressesSchema>) => {
    await updateCustomerMutation.mutateAsync({
      customer: {
        id: customer.id,
        billingAddress: data.billing_address,
        shippingAddress: data.shipping_address,
      },
    })
    toast.success('Address updated')
    // The saved addresses are the next opening's starting point.
    methods.reset(data)
    onCancel()
  }
  const inputProps = {
    control: methods.control,
    direction: 'horizontal' as const,
  }

  return (
    <SidePanel
      open={visible}
      onOpenChange={open => !open && close()}
      size="md"
      dirty={methods.formState.isDirty}
    >
      <Form {...methods}>
        <form
          onSubmit={methods.handleSubmit(onSubmit)}
          className="flex min-h-0 w-full flex-1 flex-col"
        >
          <SidePanelHeader title="Edit address" />
          <SidePanelBody>
            <SidePanelSection title="Billing address">
              <InputFormField label="Line 1" name="billing_address.line1" {...inputProps} />
              <InputFormField label="Line 2" name="billing_address.line2" {...inputProps} />
              <InputFormField label="City" name="billing_address.city" {...inputProps} />
              <CountrySelect name="billing_address.country" control={methods.control} />
              <InputFormField label="State" name="billing_address.state" {...inputProps} />
              <InputFormField label="Zip code" name="billing_address.zipcode" {...inputProps} />
            </SidePanelSection>

            <SidePanelSection title="Shipping address">
              <CheckboxFormField
                name="shipping_address.sameAsBilling"
                label="Same as billing address"
                variant="card"
                control={methods.control}
              />

              {sameShippingAddress || (
                <>
                  <InputFormField
                    label="Line 1"
                    name="shipping_address.address.line1"
                    {...inputProps}
                  />
                  <InputFormField
                    label="Line 2"
                    name="shipping_address.address.line2"
                    {...inputProps}
                  />
                  <InputFormField
                    label="City"
                    name="shipping_address.address.city"
                    {...inputProps}
                  />
                  <CountrySelect
                    name="shipping_address.address.country"
                    control={methods.control}
                  />
                  <InputFormField
                    label="State"
                    name="shipping_address.address.state"
                    {...inputProps}
                  />
                  <InputFormField
                    label="Zip code"
                    name="shipping_address.address.zipcode"
                    {...inputProps}
                  />
                </>
              )}
            </SidePanelSection>
          </SidePanelBody>
          <SidePanelFooter>
            <SidePanelCancel />
            <Button
              variant="primary"
              size="sm"
              type="submit"
              data-panel-primary
              disabled={!methods.formState.isDirty || methods.formState.isSubmitting}
            >
              Save changes
            </Button>
          </SidePanelFooter>
        </form>
      </Form>
    </SidePanel>
  )
}
