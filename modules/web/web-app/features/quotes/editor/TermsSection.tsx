import {
  GenericFormField,
  InputFormField,
  Select,
  SelectContent,
  SelectFormField,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Switch,
  TextareaFormField,
  cn,
} from '@md/ui'
import { useController, useFormContext, useWatch } from 'react-hook-form'

import { SettingsGroup, SettingsRow } from '@/features/pricing/lines/Island'
import { CONTAINER } from '@/features/pricing/lines/editorStyles'
import { CollapsibleItem } from '@/features/quotes/editor/CollapsibleItem'
import { EditorSection } from '@/features/quotes/editor/EditorSection'
import {
  ACTIVATION_LABELS,
  BILLING_DAYS,
  PAYMENT_SWITCH_LABELS,
  billingDayLabel,
} from '@/features/quotes/editor/quoteLabels'
import { PaymentMethodRows } from '@/features/subscriptions/PaymentMethodRows'
import { defaultTermsWords } from '@/pages/tenants/subscription/create/BillingConfiguration'

import type { QuoteFormValues } from '@/features/quotes/editor/quoteFormSchema'
import type { PaymentChoice } from '@/features/subscriptions/paymentMethods'
import type { ReactNode } from 'react'

export const PAYMENT_LABELS: Record<QuoteFormValues['payment_methods_type'], string> = {
  online: 'Online',
  bankTransfer: 'Bank transfer',
  external: 'External',
}

/** After the quote is signed: the subscription created then, or by you from the accepted quote. */
export const SubscriptionCreationRow = () => {
  const { control } = useFormContext<QuoteFormValues>()
  return (
    <GenericFormField
      control={control}
      name="create_subscription_on_acceptance"
      render={({ field }) => (
        <SettingsRow label="Create the subscription when signed">
          <div className="flex justify-end">
            <Switch
              id="quoteCreateOnAcceptance"
              aria-label="Create the subscription when signed"
              checked={Boolean(field.value)}
              onCheckedChange={field.onChange}
            />
          </div>
        </SettingsRow>
      )}
    />
  )
}

interface PaymentSectionProps {
  netTermsDefault?: { netTerms: number; sellsCredit: boolean }
  hasOnlinePaymentProvider: boolean
  isLoadingProviders: boolean
  /** What the quote's schedule rules out: a billing day off the start. */
  rules?: { endsWithTerm: boolean; renewsOnStartDay: boolean }
  /** A template has no timeline: when it becomes active is asked here. */
  withActivation?: boolean
  /** The quote's payment schedule (one-off charges on milestones), among the payment's rows. */
  paymentSchedule?: ReactNode
  /** The quote's currency: only bank accounts in it are offered. */
  currency?: string
}

/**
 * How the quoted subscription bills, as a new subscription's: its cycle and terms, how it is paid
 * (and the quote's payment schedule), then (folded) what its invoices carry.
 */
export const PaymentSection = ({
  netTermsDefault,
  hasOnlinePaymentProvider,
  isLoadingProviders,
  rules = { endsWithTerm: false, renewsOnStartDay: false },
  withActivation = false,
  paymentSchedule,
  currency,
}: PaymentSectionProps) => {
  const { control } = useFormContext<QuoteFormValues>()
  const [activationCondition, paymentMethodsType, customerId] = useWatch({
    control,
    name: ['activation_condition', 'payment_methods_type', 'customer_id'],
  })
  // Edited as fields, so the autosave sees each change.
  const card = useController({ control, name: 'card_enabled' }).field
  const directDebit = useController({ control, name: 'direct_debit_enabled' }).field
  const bankAccount = useController({ control, name: 'bank_account_id' }).field
  const changePaymentMethods = (patch: Partial<PaymentChoice>) => {
    if (patch.cardEnabled !== undefined) card.onChange(patch.cardEnabled)
    if (patch.directDebitEnabled !== undefined) directDebit.onChange(patch.directDebitEnabled)
    if ('bankAccountId' in patch) bankAccount.onChange(patch.bankAccountId)
  }

  const noProvider = !isLoadingProviders && !hasOnlinePaymentProvider
  const offlinePayment = paymentMethodsType === 'bankTransfer' || paymentMethodsType === 'external'
  const chargeDisabled = noProvider || offlinePayment
  const [autoAdvance, memo, netTerms] = useWatch({
    control,
    name: ['auto_advance_invoices', 'invoice_memo', 'net_terms'],
  })

  return (
    <EditorSection id="quote-payment" title="Billing configuration">
      <div className={cn(CONTAINER, 'px-3.5 py-1')}>
        <SettingsGroup title="Cycle and terms">
          <SettingsRow label="Billing cycle">
            {rules.renewsOnStartDay ? (
              <span className="block pt-1.5">On the start day</span>
            ) : (
              <GenericFormField
                control={control}
                name="billing_day_anchor"
                render={({ field }) => (
                  <Select
                    value={field.value ? String(field.value) : 'start'}
                    onValueChange={v => field.onChange(v === 'start' ? undefined : Number(v))}
                  >
                    <SelectTrigger aria-label="Billing cycle">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value="start">{billingDayLabel()}</SelectItem>
                      {BILLING_DAYS.map(day => (
                        <SelectItem key={day} value={String(day)}>
                          {billingDayLabel(day)}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                )}
              />
            )}
          </SettingsRow>
          <SettingsRow label="Net terms">
            <InputFormField
              name="net_terms"
              control={control}
              type="number"
              min={0}
              rightText={
                netTerms === undefined || netTerms === null || String(netTerms) === ''
                  ? undefined
                  : 'days'
              }
              placeholder={netTermsDefault && defaultTermsWords(netTermsDefault.netTerms)}
            />
          </SettingsRow>
          {withActivation && (
            <SettingsRow label="Becomes active">
              <SelectFormField
                name="activation_condition"
                placeholder="Select when it becomes active"
                control={control}
              >
                <SelectItem value="ON_START">{ACTIVATION_LABELS.ON_START}</SelectItem>
                <SelectItem value="ON_CHECKOUT" disabled={noProvider}>
                  {ACTIVATION_LABELS.ON_CHECKOUT}
                  {noProvider && ' (needs a payment provider)'}
                </SelectItem>
                <SelectItem value="MANUAL">{ACTIVATION_LABELS.MANUAL}</SelectItem>
              </SelectFormField>
            </SettingsRow>
          )}
        </SettingsGroup>
        <SettingsGroup title="Payment">
          <SettingsRow label="Payment method">
            <SelectFormField
              name="payment_methods_type"
              placeholder="Select payment method type"
              control={control}
            >
              <SelectItem value="online">Online (card, direct debit)</SelectItem>
              <SelectItem value="bankTransfer" disabled={activationCondition === 'ON_CHECKOUT'}>
                Bank transfer
              </SelectItem>
              <SelectItem value="external" disabled={activationCondition === 'ON_CHECKOUT'}>
                External
              </SelectItem>
            </SelectFormField>
          </SettingsRow>
          <PaymentMethodRows
            customerId={customerId || undefined}
            currency={currency}
            value={{
              paymentMethodsType,
              cardEnabled: card.value ?? true,
              directDebitEnabled: directDebit.value ?? true,
              bankAccountId: bankAccount.value,
            }}
            onChange={changePaymentMethods}
          />
          <SettingsRow
            label={PAYMENT_SWITCH_LABELS.charge_automatically}
            hint={noProvider ? 'No card or direct debit provider' : undefined}
          >
            <div className="flex justify-end">
              <GenericFormField
                control={control}
                name="charge_automatically"
                render={({ field }) => (
                  <Switch
                    id="chargeAutomatically"
                    aria-label={PAYMENT_SWITCH_LABELS.charge_automatically}
                    checked={field.value && !chargeDisabled}
                    onCheckedChange={field.onChange}
                    disabled={chargeDisabled}
                  />
                )}
              />
            </div>
          </SettingsRow>
          {paymentSchedule}
        </SettingsGroup>
      </div>

      <CollapsibleItem
        title="Invoices"
        summary={
          <>
            {autoAdvance ? 'Finalized automatically' : 'Reviewed before finalizing'} ·{' '}
            {memo ? 'a memo' : 'no memo'}
          </>
        }
      >
        <SettingsRow label={PAYMENT_SWITCH_LABELS.auto_advance_invoices}>
          <div className="flex justify-end">
            <GenericFormField
              control={control}
              name="auto_advance_invoices"
              render={({ field }) => (
                <Switch
                  id="autoAdvanceInvoices"
                  aria-label={PAYMENT_SWITCH_LABELS.auto_advance_invoices}
                  checked={field.value}
                  onCheckedChange={field.onChange}
                />
              )}
            />
          </div>
        </SettingsRow>
        <SettingsRow label="Invoice memo" stacked>
          <TextareaFormField
            name="invoice_memo"
            label=""
            control={control}
            placeholder="A note printed on every invoice"
            rows={2}
          />
        </SettingsRow>
      </CollapsibleItem>
    </EditorSection>
  )
}
