import { useQuery } from '@connectrpc/connect-query'
import {
  Alert,
  Button,
  CheckboxFormField,
  DateFormField,
  FormControl,
  FormField,
  FormItem,
  FormLabel,
  InputFormField,
  Label,
  RadioGroup,
  RadioGroupItem,
  SidePanelSection,
} from '@md/ui'
import { parseISO } from 'date-fns'
import { Minus, Plus } from 'lucide-react'
import { useEffect, useState } from 'react'
import { Control, useFormContext, useWatch } from 'react-hook-form'

import { CountrySelect } from '@/components/CountrySelect'
import { InvoiceLanguageSelect } from '@/components/InvoiceLanguageSelect'
import { TimezoneSelect } from '@/components/TimezoneSelect'
import { CustomPropertiesFields } from '@/features/customproperties/CustomPropertiesFields'
import { CustomerFormSchema } from '@/lib/schemas/customers'
import { customerToday } from '@/lib/utils/customerDay'
import { scheduledMoveLabel } from '@/lib/utils/timezones'
import { getEarliestTimezoneChangeDay } from '@/rpc/api/customers/v1/customers-CustomersService_connectquery'
import { CustomPropertyEntityType } from '@/rpc/api/customproperties/v1/models_pb'

import { CustomerTaxFields } from './CustomerTaxFields'

interface CustomerFormFieldsProps<T extends CustomerFormSchema> {
  control: Control<T>
  initialShowShippingAddress?: boolean
  /** Editing a customer: the zone it is in today and any move not taken effect yet. */
  timezoneSwitch?: TimezoneSwitch
}

export interface TimezoneSwitch {
  customerId: string
  current: string
  scheduled?: { timezone: string; effectiveOn?: string }
}

export const CustomerFormFields = <T extends CustomerFormSchema>({
  control: _control,
  initialShowShippingAddress = false,
  timezoneSwitch,
}: CustomerFormFieldsProps<T>) => {
  const [showShippingAddress, setShowShippingAddress] = useState(initialShowShippingAddress)

  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const control = _control as any as Control<CustomerFormSchema>

  const customerType = useWatch({ control, name: 'customerType' })
  const { setValue } = useFormContext<CustomerFormSchema>()
  const timezone = useWatch({ control, name: 'timezone' })
  const moving = timezoneSwitch !== undefined && !!timezone && timezone !== timezoneSwitch.current
  const scheduled = timezoneSwitch?.scheduled
  const keepsScheduled = scheduled !== undefined && timezone === scheduled.timezone
  const earliestQuery = useQuery(
    getEarliestTimezoneChangeDay,
    { customerId: timezoneSwitch?.customerId ?? '', timezone: timezone ?? '' },
    { enabled: moving }
  )
  const earliestOn = earliestQuery.data?.effectiveOn
  const earliest = earliestOn ? parseISO(earliestOn) : undefined
  // A customer not billed yet takes the new zone today, so there is no day to pick.
  const atOnce = !!earliestOn && earliestOn === customerToday(timezoneSwitch?.current)

  // A new zone starts on the earliest day allowed; the pending move's zone, picked again, its own.
  const scheduledOn = keepsScheduled ? scheduled?.effectiveOn : undefined
  useEffect(() => {
    if (scheduledOn) {
      setValue('timezoneEffectiveOn', parseISO(scheduledOn), { shouldDirty: true })
    } else if (moving && !keepsScheduled && earliestOn) {
      setValue('timezoneEffectiveOn', parseISO(earliestOn), { shouldDirty: true })
    }
  }, [moving, keepsScheduled, scheduledOn, earliestOn, setValue])
  const isIndividual = customerType === 'INDIVIDUAL'

  return (
    <>
      {/* Sections of the side panel: hairlines between them, 13px headings. */}
      <SidePanelSection title="Customer details">
        <FormField
          control={control}
          name="customerType"
          render={({ field }) => (
            <FormItem className="space-y-1">
              <FormLabel>Type</FormLabel>
              <FormControl>
                <RadioGroup
                  value={field.value}
                  onValueChange={field.onChange}
                  className="flex items-center gap-4 h-8"
                >
                  <div className="flex items-center space-x-2">
                    <RadioGroupItem value="COMPANY" id="customer-type-company" />
                    <Label htmlFor="customer-type-company" className="font-normal cursor-pointer">
                      Company
                    </Label>
                  </div>
                  <div className="flex items-center space-x-2">
                    <RadioGroupItem value="INDIVIDUAL" id="customer-type-individual" />
                    <Label
                      htmlFor="customer-type-individual"
                      className="font-normal cursor-pointer"
                    >
                      Individual
                    </Label>
                  </div>
                </RadioGroup>
              </FormControl>
            </FormItem>
          )}
        />
        {!isIndividual && (
          <InputFormField
            control={control}
            required
            label="Name"
            name="name"
            layout="horizontal"
            placeholder="ACME Inc"
          />
        )}
        {isIndividual && (
          <>
            <InputFormField
              control={control}
              required
              label="First name"
              name="firstName"
              layout="horizontal"
            />
            <InputFormField
              control={control}
              required
              label="Last name"
              name="lastName"
              layout="horizontal"
            />
          </>
        )}
        <InputFormField
          control={control}
          label="Alias (external ID)"
          name="alias"
          layout="horizontal"
          placeholder="customer-r23kr"
        />
        <InputFormField
          control={control}
          label="Email"
          name="email"
          layout="horizontal"
          type="email"
          placeholder={isIndividual ? 'jane@example.com' : 'account@company.com'}
        />
        <InputFormField
          control={control}
          label="Invoicing email"
          name="invoicingEmail"
          layout="horizontal"
          type="email"
          placeholder={isIndividual ? 'jane@example.com' : 'billing@company.com'}
        />
        <InputFormField
          control={control}
          label="Phone"
          name="phone"
          layout="horizontal"
          type="tel"
        />
        <InvoiceLanguageSelect
          control={control}
          name="preferredLanguage"
          label="Preferred language"
          layout="horizontal"
        />
        <TimezoneSelect
          control={control}
          name="timezone"
          layout="horizontal"
          description="Billing days start at midnight in this timezone, and reminders go out at their send hour in it."
        />
        {moving && !atOnce && (
          <DateFormField
            control={control}
            name="timezoneEffectiveOn"
            label="Effective date"
            layout="horizontal"
            clearable={false}
            disabledDays={earliest ? { before: earliest } : undefined}
            description="The first day billed in the new timezone."
          />
        )}
        {scheduled && keepsScheduled && (
          <Alert variant="default" className="flex items-center justify-between text-xs">
            <span>{scheduledMoveLabel(scheduled)}.</span>
            <Button
              type="button"
              variant="secondary"
              size="sm"
              onClick={() => {
                setValue('timezone', timezoneSwitch?.current, { shouldDirty: true })
                setValue('timezoneEffectiveOn', undefined, { shouldDirty: true })
              }}
            >
              Cancel move
            </Button>
          </Alert>
        )}
      </SidePanelSection>

      <SidePanelSection title="Billing address">
        <InputFormField
          control={control}
          label="Address line 1"
          name="billingAddress.line1"
          layout="horizontal"
        />
        <InputFormField
          control={control}
          label="Address line 2"
          name="billingAddress.line2"
          layout="horizontal"
        />
        <InputFormField
          control={control}
          label="City"
          name="billingAddress.city"
          layout="horizontal"
        />
        <InputFormField
          control={control}
          label="State/Province"
          name="billingAddress.state"
          layout="horizontal"
        />
        <InputFormField
          control={control}
          label="Postal code"
          name="billingAddress.zipCode"
          layout="horizontal"
        />
        <CountrySelect
          control={control}
          label="Country"
          required={isIndividual}
          name="billingAddress.country"
          className="col-span-8 bg-input text-muted-foreground"
          layout="horizontal"
        />
      </SidePanelSection>

      <SidePanelSection title={isIndividual ? undefined : 'Tax information'}>
        <CustomerTaxFields key={customerType} control={control} />
      </SidePanelSection>

      <SidePanelSection
        title="Shipping address"
        actions={
          !showShippingAddress && (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              hasIcon
              onClick={() => setShowShippingAddress(true)}
              className="text-muted-foreground"
            >
              <Plus size={14} /> Add shipping address
            </Button>
          )
        }
      >
        {showShippingAddress && (
          <ShippingAddressFields control={control} onRemove={() => setShowShippingAddress(false)} />
        )}
      </SidePanelSection>

      <CustomPropertiesFields
        control={control}
        entityType={CustomPropertyEntityType.CUSTOMER}
        titleClassName="font-semibold text-base"
        layout="horizontal"
      />
    </>
  )
}

interface ShippingAddressFieldsProps {
  control: Control<CustomerFormSchema>
  onRemove: () => void
}

const ShippingAddressFields = ({ control, onRemove }: ShippingAddressFieldsProps) => {
  const sameAsBilling = useWatch({ control, name: 'shippingAddress.sameAsBilling' })

  return (
    <>
      <CheckboxFormField
        control={control}
        label="Same as billing address"
        name="shippingAddress.sameAsBilling"
      />

      {!sameAsBilling && (
        <>
          <InputFormField
            control={control}
            label="Address line 1"
            name="shippingAddress.address.line1"
            layout="horizontal"
          />
          <InputFormField
            control={control}
            label="Address line 2"
            name="shippingAddress.address.line2"
            layout="horizontal"
          />
          <InputFormField
            control={control}
            label="City"
            name="shippingAddress.address.city"
            layout="horizontal"
          />
          <InputFormField
            control={control}
            label="State/Province"
            name="shippingAddress.address.state"
            layout="horizontal"
          />
          <InputFormField
            control={control}
            label="Postal code"
            name="shippingAddress.address.zipCode"
            layout="horizontal"
          />
          <CountrySelect
            control={control}
            label="Country"
            name="shippingAddress.address.country"
            className="col-span-8 bg-input text-muted-foreground"
            layout="horizontal"
          />
        </>
      )}

      <Button
        type="button"
        variant="ghost"
        size="sm"
        onClick={onRemove}
        className="text-muted-foreground"
      >
        <Minus size={16} className="mr-1" />
        Remove shipping address
      </Button>
    </>
  )
}
