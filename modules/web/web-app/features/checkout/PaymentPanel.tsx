import { Code, ConnectError } from '@connectrpc/connect'
import { useMutation } from '@connectrpc/connect-query'
import { Elements, useElements, useStripe } from '@stripe/react-stripe-js'
import { AlertCircle, Building, CreditCard, ExternalLink } from 'lucide-react'
import { Fragment, useCallback, useEffect, useMemo, useState } from 'react'

import { Slot, hasSlot } from '@/edition'
import { paymentMethodLabel, paymentMethodParts } from '@/features/credit/paymentMethods'
import { connectorDisplayName } from '@/features/payments/providers'
import { useQuery } from '@/lib/connectrpc'
import { ConnectorProviderEnum, MandateSetupMode } from '@/rpc/api/connectors/v1/models_pb'
import {
  CustomerPaymentMethod,
  CustomerPaymentMethod_PaymentMethodTypeEnum,
} from '@/rpc/api/customers/v1/models_pb'
import { ConnectionTypeEnum } from '@/rpc/portal/shared/v1/models_pb'
import {
  addPaymentMethod,
  setupIntent,
} from '@/rpc/portal/shared/v1/shared-PortalSharedService_connectquery'

import { CardBrandLogo } from './components/CardBrandLogo'
import { MockPaymentFields } from './components/MockPaymentFields'
import { PaymentForm } from './components/PaymentForm'
import { ReadonlyPaymentView } from './components/ReadonlyPaymentView'
import { buildStripeAppearance } from './stripeAppearance'
import { getStripePromise } from './stripeClient'
import { PaymentMethodSelection, PaymentPanelProps, PaymentState } from './types'
import { useMockScenario } from './useMockScenario'
import { hostedRedirectHelperText, isHostedRedirect, useRailTabs } from './useRailTabs'
import {
  HostedRail,
  hostedReturnTarget,
  hostedReturnUrl,
  stashHostedDeparture,
  stashHostedPreAttempt,
} from './utils/hostedReturn'
import { hostedLinkClick, withHostedTab } from './utils/hostedTab'

const attribution = 'Powered by Meteroid'

const railIcon = (rail: HostedRail) => (rail === 'card' ? CreditCard : Building)

/** `InvalidArgument` and `FailedPrecondition` carry customer-facing provider text: shown
 *  without the "[code]" prefix. */
const errorText = (err: unknown, fallback: string) => {
  if (
    err instanceof ConnectError &&
    (err.code === Code.InvalidArgument || err.code === Code.FailedPrecondition) &&
    err.rawMessage
  ) {
    return err.rawMessage
  }
  return err instanceof Error && err.message ? err.message : fallback
}

/** Which tab a saved payment method belongs under. Everything that isn't a
 *  card (SEPA/ACH/BACS/bank account) is a direct-debit method. */
const tabForMethodType = (
  t: CustomerPaymentMethod_PaymentMethodTypeEnum
): 'card' | 'directDebit' =>
  t === CustomerPaymentMethod_PaymentMethodTypeEnum.CARD ? 'card' : 'directDebit'

/** One selectable saved-method row (card or bank account). Shared by the Stripe
 *  panel and the GoCardless saved-mandate panel. */
const SavedMethodRow: React.FC<{
  method: CustomerPaymentMethod
  selected: boolean
  isDefault: boolean
  onSelect: () => void
}> = ({ method, selected, isDefault, onSelect }) => {
  const isCard = method.paymentMethodType === CustomerPaymentMethod_PaymentMethodTypeEnum.CARD
  const { name, digits } = paymentMethodParts(method)
  return (
    <div
      className="flex items-center p-2 border rounded-md mb-2 cursor-pointer"
      style={{
        borderColor: selected ? 'var(--mtp-accent)' : 'var(--mtp-border)',
        background: selected ? 'var(--mtp-accent-weak)' : 'transparent',
      }}
      onClick={onSelect}
    >
      <div
        className="w-3 h-3 rounded-full border flex items-center justify-center mr-3"
        style={{ borderColor: selected ? 'var(--mtp-accent)' : 'var(--mtp-border-2)' }}
      >
        {selected && (
          <div className="w-2 h-2 rounded-full" style={{ background: 'var(--mtp-accent)' }}></div>
        )}
      </div>

      {isCard ? (
        <>
          <CreditCard size={20} className="mr-3 shrink-0" style={{ color: 'var(--mtp-text-2)' }} />
          <div className="min-w-0">
            <div className="font-medium text-sm truncate">{paymentMethodLabel(method)}</div>
            <div className="text-xs" style={{ color: 'var(--mtp-text-2)' }}>
              Expires {method.cardExpMonth?.toString().padStart(2, '0')}/
              {method.cardExpYear?.toString().slice(-2)}
            </div>
          </div>
          <div className="ml-auto flex items-center gap-2 shrink-0">
            {isDefault && (
              <div
                className="text-xs font-medium rounded px-2 py-1"
                style={{ background: 'var(--mtp-surface-2)', color: 'var(--mtp-text-2)' }}
              >
                Default
              </div>
            )}
            {method.cardBrand && <CardBrandLogo brand={method.cardBrand} />}
          </div>
        </>
      ) : (
        <>
          <Building size={20} className="mr-3 shrink-0" style={{ color: 'var(--mtp-text-2)' }} />
          <div className="min-w-0">
            <div className="font-medium truncate">{name}</div>
            {digits && (
              <div className="text-xs" style={{ color: 'var(--mtp-text-2)' }}>
                {digits}
              </div>
            )}
          </div>
          {isDefault && (
            <div
              className="ml-auto text-xs font-medium rounded px-2 py-1 shrink-0"
              style={{ background: 'var(--mtp-surface-2)', color: 'var(--mtp-text-2)' }}
            >
              Default
            </div>
          )}
        </>
      )}
    </div>
  )
}

/** Saved-method panel for hosted-redirect providers: charge the saved method
 *  off-session. "Add new" opens the hosted flow via `addNewUrl` or `onAddNew`
 *  (the hosted intent must only be minted by the click, never on render). */
const SavedMandatePanel: React.FC<{
  methods: CustomerPaymentMethod[]
  customer?: PaymentPanelProps['customer']
  onPaymentSubmit: (paymentMethodId: string) => Promise<void>
  addNewUrl?: string
  /** Click-driven hosted initiation; redirects on success (never resolves). */
  onAddNew?: () => Promise<void>
  rail: HostedRail
  /** Run synchronously before the hosted "add new method" flow navigates away. */
  onBeforeRedirect?: () => void
}> = ({ methods, customer, onPaymentSubmit, addNewUrl, onAddNew, rail, onBeforeRedirect }) => {
  const [selectedId, setSelectedId] = useState<string>(
    methods.find(m => m.id === customer?.currentPaymentMethodId)?.id ?? methods[0]?.id ?? ''
  )
  const [state, setState] = useState<PaymentState>(PaymentState.INITIAL)
  const [error, setError] = useState<string | null>(null)

  const handlePay = async () => {
    if (!selectedId) return
    setState(PaymentState.PROCESSING)
    setError(null)
    try {
      await onPaymentSubmit(selectedId)
      setState(PaymentState.SUCCESS)
    } catch (err) {
      setError(errorText(err, 'An error occurred during payment processing'))
      setState(PaymentState.ERROR)
    }
  }

  const handleAddNew = async () => {
    if (!onAddNew) return
    setState(PaymentState.PROCESSING)
    setError(null)
    try {
      // Redirects to the provider-hosted page on success; never resolves.
      await withHostedTab(async () => {
        onBeforeRedirect?.()
        await onAddNew()
      })
    } catch (err) {
      setError(errorText(err, 'Unable to start the hosted payment'))
      setState(PaymentState.ERROR)
    }
  }

  const addNewContent = (
    <>
      {rail === 'card' ? (
        <CreditCard size={20} className="mr-3 shrink-0" style={{ color: 'var(--mtp-text-2)' }} />
      ) : (
        <Building size={20} className="mr-3 shrink-0" style={{ color: 'var(--mtp-text-2)' }} />
      )}
      <span>
        {rail !== 'card'
          ? 'Set up a new bank account'
          : onAddNew
            ? 'Pay with a new card'
            : 'Add a new card'}
      </span>
      <ExternalLink size={14} className="ml-auto shrink-0" style={{ color: 'var(--mtp-text-2)' }} />
    </>
  )

  return (
    <div className="max-w-md mx-auto text-sm">
      <div className="text-sm font-medium mb-4">Pay with</div>
      <div className="mb-4">
        {methods.map(method => (
          <SavedMethodRow
            key={method.id}
            method={method}
            selected={selectedId === method.id}
            isDefault={customer?.currentPaymentMethodId === method.id}
            onSelect={() => setSelectedId(method.id)}
          />
        ))}
      </div>

      {addNewUrl ? (
        <a
          href={addNewUrl}
          onClick={hostedLinkClick(onBeforeRedirect)}
          className="flex items-center p-4 mb-2 border rounded-md hover:opacity-90"
          style={{ borderColor: 'var(--mtp-border)' }}
        >
          {addNewContent}
        </a>
      ) : onAddNew ? (
        <button
          type="button"
          onClick={handleAddNew}
          disabled={state === PaymentState.PROCESSING}
          className="w-full flex items-center p-4 mb-2 border rounded-md hover:opacity-90 disabled:cursor-not-allowed disabled:opacity-60"
          style={{ borderColor: 'var(--mtp-border)' }}
        >
          {addNewContent}
        </button>
      ) : null}

      {error && (
        <div
          className="mb-4 p-3 rounded-lg text-sm flex items-start"
          style={{ background: 'var(--mtp-danger-bg)', color: 'var(--mtp-danger)' }}
        >
          <AlertCircle size={16} className="mr-2 mt-0.5 shrink-0" />
          <span>{error}</span>
        </div>
      )}

      <button
        type="button"
        onClick={handlePay}
        disabled={state === PaymentState.PROCESSING || !selectedId}
        className="w-full mt-2 py-3 rounded-lg transition-all font-medium disabled:cursor-not-allowed disabled:opacity-60 hover:opacity-90"
        style={{ background: 'var(--mtp-accent)', color: 'var(--mtp-on-accent)' }}
      >
        {state === PaymentState.PROCESSING ? (
          <div className="flex items-center justify-center">
            <div className="w-4 h-4 border-2 border-current border-t-transparent rounded-full animate-spin mr-2"></div>
            Processing...
          </div>
        ) : (
          'Pay'
        )}
      </button>
    </div>
  )
}

/** What the wrapper gives an embedded panel: its rail, and how a new method declined by its first
 *  payment (and so not kept) is replaced. */
type EmbeddedPanelProps = PaymentPanelProps & {
  activeConnectionId: string
  activeConnectionType: 'card' | 'directDebit'
  /** The new method was declined and not kept: the provider's setup must start over. */
  onNewMethodDiscarded?: (error: string) => void
  /** The error to show when the panel mounts again after a discarded method. */
  initialError?: string
}

/** Provider-agnostic body of the embedded flow. The provider supplies the fields for a new method
 *  and the confirm step that turns them into an external payment method id; saved methods, submit
 *  and error handling are shared. */
const PaymentPanelInner: React.FC<
  EmbeddedPanelProps & {
    newMethodFields: React.ReactNode
    /** Confirms the new method with the provider; resolves to its external id. */
    confirmNewMethod: () => Promise<string>
    /** Provider SDK not ready yet: keep the submit button disabled. */
    providerNotReady?: boolean
    /** Identity of the new method being entered, when the provider knows it. A change means a
     *  different instrument, so a method attached by an earlier attempt must not be reused. */
    newMethodKey?: string
  }
> = ({
  customer,
  paymentMethods,
  submitLabel,
  onPaymentSubmit,
  onPaymentMethodAttached,
  activeConnectionId,
  activeConnectionType,
  newMethodFields,
  confirmNewMethod,
  providerNotReady,
  newMethodKey,
  onNewMethodDiscarded,
  initialError,
}) => {
  const [paymentState, setPaymentState] = useState<PaymentState>(
    initialError ? PaymentState.ERROR : PaymentState.INITIAL
  )
  const [paymentError, setPaymentError] = useState<string | null>(initialError ?? null)
  const [selectedPaymentMethod, setSelectedPaymentMethod] = useState<PaymentMethodSelection | null>(
    null
  )
  // A SetupIntent can be confirmed exactly once. If a later step fails (e.g. the
  // customer dismisses the 3DS challenge), we must not re-run confirmSetup on
  // the now-consumed intent; remember the attached method and reuse it on retry.
  const [attachedPaymentMethodId, setAttachedPaymentMethodId] = useState<string | null>(null)
  // A first payment declined on the new method removes it: the refreshed list tells.
  const [declinedNewMethod, setDeclinedNewMethod] = useState<{
    id: string
    error: string
  } | null>(null)

  useEffect(() => {
    setAttachedPaymentMethodId(null)
  }, [newMethodKey])

  useEffect(() => {
    if (!declinedNewMethod) return
    setDeclinedNewMethod(null)
    if (!paymentMethods.some(m => m.id === declinedNewMethod.id)) {
      setAttachedPaymentMethodId(null)
      onNewMethodDiscarded?.(declinedNewMethod.error)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [paymentMethods])

  const addPaymentMethodMutation = useMutation(addPaymentMethod)

  // Only saved methods that belong under the active tab (a bank account under
  // Direct Debit, a card under Card) — never show a bank account on the Card tab.
  const savedMethodsForTab = paymentMethods.filter(
    m => tabForMethodType(m.paymentMethodType) === activeConnectionType
  )

  useEffect(() => {
    if (savedMethodsForTab.length > 0) {
      // Prefer the customer's default method if it's usable on this tab, else the
      // first method that is; only then fall back to "add a new one".
      const defaultMethodId = customer?.currentPaymentMethodId
      const defaultMethod =
        savedMethodsForTab.find(pm => pm.id === defaultMethodId) ?? savedMethodsForTab[0]
      setSelectedPaymentMethod({ type: 'saved', id: defaultMethod.id })
    } else {
      setSelectedPaymentMethod({ type: 'new', methodType: activeConnectionType })
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [paymentMethods, customer, activeConnectionType])

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault()
    if (!selectedPaymentMethod) {
      setPaymentError('Please select a payment method')
      return
    }

    setPaymentState(PaymentState.PROCESSING)
    setPaymentError(null)
    let newMethodId: string | null = null

    try {
      if (selectedPaymentMethod.type === 'saved') {
        await onPaymentSubmit(selectedPaymentMethod.id)
        setPaymentState(PaymentState.SUCCESS)
      } else if (
        selectedPaymentMethod.type === 'new' &&
        (selectedPaymentMethod.methodType === 'card' ||
          selectedPaymentMethod.methodType === 'directDebit')
      ) {
        // On a retry after a partial failure the intent was already confirmed
        // and the method attached — go straight to payment, don't re-confirm.
        let paymentMethodId = attachedPaymentMethodId

        if (!paymentMethodId) {
          const externalPaymentMethodId = await confirmNewMethod()

          const res = await addPaymentMethodMutation.mutateAsync({
            connectionId: activeConnectionId,
            externalPaymentMethodId,
            forPayment: true,
          })

          if (!res.paymentMethod?.id) {
            throw new Error('Payment method creation failed. No id returned')
          }

          paymentMethodId = res.paymentMethod.id
          setAttachedPaymentMethodId(paymentMethodId)
          // Let the parent refresh its payment-method list so the newly
          // attached method is present/selectable.
          onPaymentMethodAttached?.()
        }

        newMethodId = paymentMethodId
        await onPaymentSubmit(paymentMethodId)
        setPaymentState(PaymentState.SUCCESS)
      }
    } catch (err) {
      console.error('Payment error:', err)
      const error = errorText(err, 'An error occurred during payment processing')
      setPaymentError(error)
      setPaymentState(PaymentState.ERROR)
      if (newMethodId && onPaymentMethodAttached) {
        setDeclinedNewMethod({ id: newMethodId, error })
        onPaymentMethodAttached()
      }
    }
  }

  return (
    <form onSubmit={handleSubmit} className="max-w-md mx-auto">
      {/* Payment method selection */}
      <div className="mb-8  text-sm">
        <div className="text-sm font-medium mb-4">Pay with</div>

        {/* Saved payment methods usable on this tab */}
        {savedMethodsForTab.length > 0 && (
          <div className="mb-4">
            {savedMethodsForTab.map(method => (
              <SavedMethodRow
                key={method.id}
                method={method}
                selected={
                  selectedPaymentMethod?.type === 'saved' && selectedPaymentMethod.id === method.id
                }
                isDefault={customer?.currentPaymentMethodId === method.id}
                onSelect={() => setSelectedPaymentMethod({ type: 'saved', id: method.id })}
              />
            ))}
          </div>
        )}

        <div className="mb-2">
          {/* Add new payment method options */}
          {savedMethodsForTab.length > 0 && (
            <>
              <div
                className="flex items-center p-4 border rounded-md cursor-pointer"
                style={{
                  borderColor:
                    selectedPaymentMethod?.type === 'new' &&
                    selectedPaymentMethod.methodType === activeConnectionType
                      ? 'var(--mtp-accent)'
                      : 'var(--mtp-border)',
                  background:
                    selectedPaymentMethod?.type === 'new' &&
                    selectedPaymentMethod.methodType === activeConnectionType
                      ? 'var(--mtp-accent-weak)'
                      : 'transparent',
                }}
                onClick={() =>
                  setSelectedPaymentMethod({ type: 'new', methodType: activeConnectionType })
                }
              >
                <div
                  className="w-3 h-3 rounded-full border flex items-center justify-center mr-3"
                  style={{
                    borderColor:
                      selectedPaymentMethod?.type === 'new' &&
                      selectedPaymentMethod.methodType === activeConnectionType
                        ? 'var(--mtp-accent)'
                        : 'var(--mtp-border-2)',
                  }}
                >
                  {selectedPaymentMethod?.type === 'new' &&
                    selectedPaymentMethod.methodType === activeConnectionType && (
                      <div
                        className="w-2 h-2 rounded-full"
                        style={{ background: 'var(--mtp-accent)' }}
                      ></div>
                    )}
                </div>
                {activeConnectionType === 'card' ? (
                  <>
                    <CreditCard size={20} className="mr-3" style={{ color: 'var(--mtp-text-2)' }} />
                    <span>Add a credit card</span>
                  </>
                ) : (
                  <>
                    <Building size={20} className="mr-3" style={{ color: 'var(--mtp-text-2)' }} />
                    <span>Link a bank account</span>
                  </>
                )}
              </div>
            </>
          )}

          {selectedPaymentMethod?.type === 'new' &&
            selectedPaymentMethod.methodType === activeConnectionType &&
            newMethodFields}
        </div>
      </div>

      {/* Error message */}
      {paymentError && (
        <div
          className="mb-4 p-3 rounded-lg text-sm flex items-start"
          style={{ background: 'var(--mtp-danger-bg)', color: 'var(--mtp-danger)' }}
        >
          <AlertCircle size={16} className="mr-2 mt-0.5 shrink-0" />
          <span>{paymentError}</span>
        </div>
      )}

      {/* Submit button */}
      <button
        type="submit"
        disabled={paymentState === PaymentState.PROCESSING || providerNotReady}
        className="w-full py-3 rounded-lg transition-all font-medium disabled:cursor-not-allowed disabled:opacity-60 hover:opacity-90"
        style={{ background: 'var(--mtp-accent)', color: 'var(--mtp-on-accent)' }}
      >
        {paymentState === PaymentState.PROCESSING ? (
          <div className="flex items-center justify-center">
            <div className="w-4 h-4 border-2 border-current border-t-transparent rounded-full animate-spin mr-2"></div>
            Processing...
          </div>
        ) : (
          submitLabel
        )}
      </button>

      {/* Security info
      <div className="flex items-center text-xs text-gray-500 mt-6">
        <Lock size={12} className="mr-2" />
        <span>Your payment information is encrypted and secure</span>
      </div> */}

      {/* Footer */}
      <div
        className="mt-8 flex items-center justify-between text-xs"
        style={{ color: 'var(--mtp-text-2)' }}
      >
        <div>
          {hasSlot('paymentPanel.attribution') ? (
            <Slot name="paymentPanel.attribution" attribution={attribution} />
          ) : (
            attribution
          )}
        </div>
        <div className="flex space-x-4">
          <a
            href="https://meteroid.com/terms"
            className="hover:opacity-80"
            target="_blank"
            rel="noopener noreferrer"
          >
            Terms
          </a>
          <a
            href="https://meteroid.com/privacy"
            className="hover:opacity-80"
            target="_blank"
            rel="noopener noreferrer"
          >
            Privacy
          </a>
        </div>
      </div>
    </form>
  )
}

/** Stripe binding of the embedded flow: Elements collects the card, the SetupIntent confirm yields
 *  the attached payment method id. */
const StripePaymentPanel: React.FC<EmbeddedPanelProps> = props => {
  const stripe = useStripe()
  const elements = useElements()
  const { customer } = props

  const confirmNewMethod = async () => {
    if (!stripe || !elements) {
      throw new Error('Stripe has not been initialized')
    }
    const { error, setupIntent } = await stripe.confirmSetup({
      elements,
      confirmParams: {
        // Stripe stores this URL: never with the page token, which the page restores on return.
        return_url: hostedReturnTarget(window.location.href),
        payment_method_data: {
          billing_details: {
            name: customer?.name,
            email: customer?.billingEmail,
          },
        },
      },
      redirect: 'if_required',
    })
    if (error) {
      throw new Error(error.message)
    }
    if (!setupIntent || !setupIntent.payment_method) {
      throw new Error('Payment method creation failed')
    }
    return setupIntent.payment_method.toString()
  }

  return (
    <PaymentPanelInner
      {...props}
      newMethodFields={<PaymentForm />}
      confirmNewMethod={confirmNewMethod}
      providerNotReady={!stripe}
    />
  )
}

/** Mock binding of the embedded flow (dev only): the chosen test scenario becomes the external
 *  payment method id, no instrument details are collected, and the backend reads the intended
 *  outcome back out of it. Remounted per tab by the caller. */
const MockPaymentPanel: React.FC<EmbeddedPanelProps> = props => {
  const rail = props.activeConnectionType
  const { scenarioId, setScenarioId, confirmNewMethod } = useMockScenario(rail)

  return (
    <PaymentPanelInner
      {...props}
      newMethodFields={
        <MockPaymentFields rail={rail} scenarioId={scenarioId} onScenarioChange={setScenarioId} />
      }
      confirmNewMethod={confirmNewMethod}
      newMethodKey={scenarioId}
    />
  )
}

/**
 * Main Payment Panel wrapper component
 * Fetches SetupIntent and initializes Stripe
 * Supports both card and direct debit payment methods
 */
export const PaymentPanel: React.FC<PaymentPanelProps> = props => {
  // Open on the tab that holds the customer's default/first saved method (so a
  // returning direct-debit customer lands on Direct Debit, not Card) — but only
  // if that rail is actually available here; otherwise fall back to whichever
  // rail is configured.
  const preferredMethod =
    props.paymentMethods.find(m => m.id === props.customer?.currentPaymentMethodId) ??
    props.paymentMethods[0]
  const preferredTab = preferredMethod
    ? tabForMethodType(preferredMethod.paymentMethodType)
    : undefined
  const [activeTab, setActiveTab] = useState<'card' | 'directDebit'>(
    preferredTab === 'directDebit' && props.directDebitConnectionId
      ? 'directDebit'
      : preferredTab === 'card' && props.cardConnectionId
        ? 'card'
        : props.cardConnectionId
          ? 'card'
          : 'directDebit'
  )
  const [discardedMethodError, setDiscardedMethodError] = useState<string>()

  // PaymentPanel is not under PortalThemeProvider; it receives the surrounding
  // pane's resolved theme so the Stripe Elements match it exactly.
  const stripeAppearance = useMemo(
    () => buildStripeAppearance(props.themeConfig),
    [props.themeConfig]
  )

  // Saved methods usable on the active tab: chargeable off-session, so the
  // hosted flow is only needed for setting up a *new* method.
  const savedMethodsForTab = props.paymentMethods.filter(
    m => tabForMethodType(m.paymentMethodType) === activeTab
  )

  // Hosted-redirect providers build their redirect_uri server-side; this URL
  // (minus stale provider params) rides along as the return target.
  const activeConnectionId =
    activeTab === 'card' ? props.cardConnectionId : props.directDebitConnectionId

  const returnUrl = useMemo(() => hostedReturnUrl(), [])

  // Hosted-checkout direct debit: ONE explicit action; no setup intent is
  // fetched (that pre-created a Billing Request on every render). Card rails
  // can't take this shortcut: the setup intent is what reveals whether the
  // card connection is Stripe (embedded) or Stancer (hosted).
  const hostedCheckoutDD =
    activeTab === 'directDebit' &&
    !props.invoiceId &&
    !!props.onHostedCheckout &&
    savedMethodsForTab.length === 0 &&
    // An embedded provider on this rail (the test gateway) takes the normal intent path.
    (!props.directDebitCapabilities || isHostedRedirect(props.directDebitCapabilities))

  // Before redirecting to a hosted flow, save the rail (the return doesn't include it) and the
  // already-failed txs, so a failure of the new charge can be told apart.
  const beforeHostedRedirect = useCallback(() => {
    stashHostedDeparture({ rail: activeTab })
    if (props.invoiceId) {
      stashHostedPreAttempt(props.invoiceId, props.preAttemptFailedTxIds ?? [])
    }
  }, [activeTab, props.invoiceId, props.preAttemptFailedTxIds])

  const startHostedCheckout = async (connectionId: string, rail: HostedRail) => {
    beforeHostedRedirect()
    await props.onHostedCheckout?.(connectionId, rail)
  }

  const setupIntentQuery = useQuery(
    setupIntent,
    {
      connectionId: activeConnectionId!,
      connectionType:
        activeTab === 'card' ? ConnectionTypeEnum.CARD : ConnectionTypeEnum.DIRECT_DEBIT,
      returnUrl,
      // Present only on the invoice-payment page: lets GoCardless's return
      // handler charge this invoice once the mandate is set up.
      invoiceId: props.invoiceId,
      // Checkout renders from the provider alone; Mollie/Stancer create the payment on click.
      descriptorOnly: !props.invoiceId && !!props.onHostedCheckout,
      // Saved to pay now: its webhook must not make it the default before the payment settles.
      forPayment: true,
    },
    { enabled: !!activeConnectionId && !hostedCheckoutDD }
  )

  // A Stripe SetupIntent is confirmed once: a card not kept needs a new one, and new Elements.
  const refetchSetupIntent = setupIntentQuery.refetch
  const replaceDiscardedMethod = useCallback(
    (error: string) => {
      setDiscardedMethodError(error)
      void refetchSetupIntent()
    },
    [refetchSetupIntent]
  )
  useEffect(() => {
    setDiscardedMethodError(undefined)
  }, [activeTab])

  const intent = setupIntentQuery.data?.setupIntent
  const intentSecret = intent?.intentSecret
  const capabilities = intent?.capabilities
  const connectionId = intent?.connectionId

  const { hasBoth, sharedProvider } = useRailTabs(
    props.cardConnectionId,
    props.directDebitConnectionId,
    capabilities,
    intent?.provider
  )

  // The tab bar must stay visible in every state (loading / error / hosted
  // redirect / Stripe) so a customer who opened the Direct Debit tab can
  // always get back to Card. Only the panel *body* switches per state.
  const renderBody = () => {
    if (hostedCheckoutDD && props.onHostedCheckout && activeConnectionId) {
      // No intent is fetched on this tab: a DD-only connection's provider isn't exposed to the portal.
      return (
        <HostedCheckoutPanel
          totalAmount={props.totalAmount}
          nothingDue={props.nothingDue}
          connectionId={activeConnectionId}
          onInitiate={startHostedCheckout}
          providerLabel={
            sharedProvider !== undefined
              ? connectorDisplayName(sharedProvider)
              : 'your payment provider'
          }
          rail="directDebit"
        />
      )
    }

    if (setupIntentQuery.isLoading) {
      return <div className="w-full p-6 lg:p-10 text-center">Loading payment options...</div>
    }

    // A view-only link (a portal token without the manage scope) may open an invoice but not pay it.
    if (
      props.invoiceId &&
      setupIntentQuery.error instanceof ConnectError &&
      setupIntentQuery.error.code === Code.PermissionDenied
    ) {
      return <ReadonlyPaymentView reason="view_only" />
    }

    // `intentSecret` can be empty: for providers collecting the invoice on their hosted page, the
    // intent is a descriptor only (the payment is created on click).
    if (setupIntentQuery.isError || !intent || !connectionId || !capabilities) {
      console.log(
        `setupIntent error: ${
          setupIntentQuery.isError ? setupIntentQuery.error : 'missing intent fields'
        } `
      )
      return (
        <div className="w-full p-6 lg:p-10 text-center text-red-600">
          Unable to initialize payment system. Please try again later.
        </div>
      )
    }

    const providerName = connectorDisplayName(intent.provider)
    const rail: HostedRail = activeTab

    if (capabilities.mandateSetupMode === MandateSetupMode.HOSTED_REDIRECT) {
      // Saved methods are charged off-session; the hosted flow is only for a new method. If the
      // provider collects the payment on its hosted page, the pay click creates it (invoice or
      // checkout); otherwise the intent secret is already the authorisation URL.
      const { onHostedInvoicePayment, onHostedCheckout } = props
      const mintOnClick = !capabilities.supportsHostedInvoicePayment
        ? undefined
        : props.invoiceId && onHostedInvoicePayment
          ? (id: string) => onHostedInvoicePayment(id, rail)
          : !props.invoiceId && onHostedCheckout
            ? (id: string) => onHostedCheckout(id, rail)
            : undefined

      if (mintOnClick) {
        if (savedMethodsForTab.length > 0) {
          return (
            <SavedMandatePanel
              methods={savedMethodsForTab}
              customer={props.customer}
              onPaymentSubmit={props.onPaymentSubmit}
              onAddNew={() => mintOnClick(connectionId)}
              rail={rail}
              onBeforeRedirect={beforeHostedRedirect}
            />
          )
        }
        return (
          <HostedCheckoutPanel
            totalAmount={props.totalAmount}
            nothingDue={props.nothingDue}
            connectionId={connectionId}
            onInitiate={async id => {
              beforeHostedRedirect()
              await mintOnClick(id)
            }}
            providerLabel={providerName}
            rail={rail}
          />
        )
      }

      if (!intentSecret) {
        return (
          <div className="w-full p-6 lg:p-10 text-center text-red-600">
            Unable to initialize payment system. Please try again later.
          </div>
        )
      }
      if (savedMethodsForTab.length > 0) {
        return (
          <SavedMandatePanel
            methods={savedMethodsForTab}
            customer={props.customer}
            onPaymentSubmit={props.onPaymentSubmit}
            addNewUrl={intentSecret}
            rail={rail}
            onBeforeRedirect={beforeHostedRedirect}
          />
        )
      }
      return (
        <HostedRedirectPanel
          authorisationUrl={intentSecret}
          providerLabel={providerName}
          rail={rail}
          helperText={hostedRedirectHelperText(
            providerName,
            rail,
            "After you confirm, you'll return here to complete your payment."
          )}
          onBeforeRedirect={beforeHostedRedirect}
        />
      )
    }

    // Test gateway: no SDK and no secret to honour, the scenario picker mints the method
    // id itself. One connection on both rails still gets a tab per rail.
    if (capabilities.isTestGateway) {
      return (
        <MockPaymentPanel
          {...props}
          activeConnectionId={connectionId}
          activeConnectionType={activeTab}
        />
      )
    }

    // Stripe Elements is the only embedded SDK in the portal.
    const stripePublishableKey = intent.providerPublicKey
    if (
      capabilities.mandateSetupMode !== MandateSetupMode.EMBEDDED_CLIENT_SECRET ||
      intent.provider !== ConnectorProviderEnum.STRIPE ||
      !intentSecret ||
      !stripePublishableKey
    ) {
      return (
        <div className="w-full p-6 lg:p-10 text-center text-red-600">
          Provider configuration is incomplete. Please contact support.
        </div>
      )
    }

    // `key={intentSecret}` remounts Elements per SetupIntent — react-stripe-js
    // ignores clientSecret changes after mount, so a tab switch would otherwise
    // leave Elements bound to the previous intent.
    return (
      <Elements
        key={intentSecret}
        stripe={getStripePromise(stripePublishableKey)}
        options={{
          clientSecret: intentSecret,
          appearance: stripeAppearance,
        }}
      >
        <StripePaymentPanel
          {...props}
          activeConnectionId={connectionId}
          activeConnectionType={activeTab}
          onNewMethodDiscarded={replaceDiscardedMethod}
          initialError={discardedMethodError}
        />
      </Elements>
    )
  }

  return (
    <div>
      {/* Tabs for card/direct debit if both are available */}
      {hasBoth && (
        <div className="flex mb-6" style={{ borderBottom: '1px solid var(--mtp-border)' }}>
          <button
            type="button"
            className="flex-1 py-3 px-4 text-sm font-medium transition-colors"
            style={
              activeTab === 'card'
                ? {
                    borderBottom: '2px solid var(--mtp-accent)',
                    color: 'var(--mtp-accent-ink)',
                  }
                : { color: 'var(--mtp-text-2)' }
            }
            onClick={() => setActiveTab('card')}
          >
            <div className="flex items-center justify-center">
              <CreditCard size={16} className="mr-2" />
              Card
            </div>
          </button>
          <button
            type="button"
            className="flex-1 py-3 px-4 text-sm font-medium transition-colors"
            style={
              activeTab === 'directDebit'
                ? {
                    borderBottom: '2px solid var(--mtp-accent)',
                    color: 'var(--mtp-accent-ink)',
                  }
                : { color: 'var(--mtp-text-2)' }
            }
            onClick={() => setActiveTab('directDebit')}
          >
            <div className="flex items-center justify-center">
              <Building size={16} className="mr-2" />
              Direct Debit
            </div>
          </button>
        </div>
      )}

      {/* Keyed per tab: a shared Mollie connection renders the same panel on both tabs. */}
      <Fragment key={activeTab}>{renderBody()}</Fragment>
    </div>
  )
}

/**
 * Renders the hosted-redirect branch for providers (GoCardless, Stancer, Mollie) that
 * collect mandate/card consent on their own UI rather than via an embedded SDK.
 *
 * Workflow:
 *   1. User clicks "Continue".
 *   2. Browser navigates to the provider's hosted authorisation page.
 *   3. Provider redirects back to our server-side return URL once the
 *      customer consents (or aborts).
 *   4. Our return-URL handler upserts the payment method and bounces the
 *      user back into the portal.
 */
const HostedRedirectPanel: React.FC<{
  authorisationUrl: string
  providerLabel: string
  rail: HostedRail
  helperText?: string
  /** Run synchronously before the hosted flow navigates away. */
  onBeforeRedirect?: () => void
}> = ({ authorisationUrl, providerLabel, rail, helperText, onBeforeRedirect }) => {
  const RailIcon = railIcon(rail)
  return (
    <div className="max-w-md mx-auto p-6">
      <div className="flex items-center gap-3 mb-6">
        <RailIcon size={28} style={{ color: 'var(--mtp-accent)' }} />
        <div>
          <div className="font-medium">
            {rail === 'card' ? 'Pay by card' : 'Pay by direct debit'}
          </div>
          <div className="text-xs text-muted-foreground">Secured by {providerLabel}</div>
        </div>
      </div>
      {helperText && <p className="text-sm text-muted-foreground mb-6">{helperText}</p>}
      <a
        href={authorisationUrl}
        onClick={hostedLinkClick(onBeforeRedirect)}
        className="w-full inline-flex items-center justify-center gap-2 py-3 rounded-lg transition-all font-medium hover:opacity-90"
        style={{ background: 'var(--mtp-accent)', color: 'var(--mtp-on-accent)' }}
      >
        <ExternalLink size={16} />
        Continue to {providerLabel}
      </a>
    </div>
  )
}

/**
 * Checkout panel for a hosted-redirect provider with no saved method: one
 * explicit click calls the InitiateHostedCheckout RPC and follows its
 * redirect next_action to the hosted authorisation page.
 */
const HostedCheckoutPanel: React.FC<{
  totalAmount: string
  nothingDue?: boolean
  connectionId: string
  onInitiate: (connectionId: string, rail: HostedRail) => Promise<void>
  providerLabel: string
  rail: HostedRail
}> = ({ totalAmount, nothingDue, connectionId, onInitiate, providerLabel, rail }) => {
  const [state, setState] = useState<PaymentState>(PaymentState.INITIAL)
  const [error, setError] = useState<string | null>(null)
  const railLabel = rail === 'card' ? 'card' : 'direct debit'
  const RailIcon = railIcon(rail)

  const handleClick = async () => {
    setState(PaymentState.PROCESSING)
    setError(null)
    try {
      // On success this redirects to the hosted page and never resolves.
      await withHostedTab(() => onInitiate(connectionId, rail))
    } catch (err) {
      setError(errorText(err, `Unable to start the ${railLabel} payment. Please try again.`))
      setState(PaymentState.ERROR)
    }
  }

  return (
    <div className="max-w-md mx-auto p-6">
      <div className="flex items-center gap-3 mb-6">
        <RailIcon size={28} style={{ color: 'var(--mtp-accent)' }} />
        <div>
          <div className="font-medium">Pay by {railLabel}</div>
          <div className="text-xs text-muted-foreground">Secured by {providerLabel}</div>
        </div>
      </div>
      <p className="text-sm text-muted-foreground mb-6">
        {nothingDue
          ? `You'll be securely redirected to save your ${rail === 'card' ? 'card' : 'bank details'}. Nothing is charged today.`
          : rail === 'card'
            ? `You'll be securely redirected to enter your card details and pay ${totalAmount}.`
            : `You'll be securely redirected to set up your bank details and pay ${totalAmount}.`}
      </p>

      {error && (
        <div
          className="mb-4 p-3 rounded-lg text-sm flex items-start"
          style={{ background: 'var(--mtp-danger-bg)', color: 'var(--mtp-danger)' }}
        >
          <AlertCircle size={16} className="mr-2 mt-0.5 shrink-0" />
          <span>{error}</span>
        </div>
      )}

      <button
        type="button"
        onClick={handleClick}
        disabled={state === PaymentState.PROCESSING}
        className="w-full inline-flex items-center justify-center gap-2 py-3 rounded-lg transition-all font-medium disabled:cursor-not-allowed disabled:opacity-60 hover:opacity-90"
        style={{ background: 'var(--mtp-accent)', color: 'var(--mtp-on-accent)' }}
      >
        {state === PaymentState.PROCESSING ? (
          <>
            <div className="w-4 h-4 border-2 border-current border-t-transparent rounded-full animate-spin" />
            Redirecting to {providerLabel}...
          </>
        ) : (
          <>
            <ExternalLink size={16} />
            {nothingDue ? `Continue by ${railLabel}` : `Pay ${totalAmount} by ${railLabel}`}
          </>
        )}
      </button>
    </div>
  )
}
