import { ConnectError } from '@connectrpc/connect'
import { useMutation } from '@connectrpc/connect-query'
import { Button, FieldLabel, Form, InputFormField, Spinner } from '@md/ui'
import { ArrowLeft } from 'lucide-react'
import { useWatch } from 'react-hook-form'
import { useNavigate } from 'react-router'
import { toast } from 'sonner'
import { z } from 'zod'

import { CountrySelect } from '@/components/CountrySelect'
import {
  INVOICE_LANGUAGE_DEFAULT,
  INVOICE_LANGUAGE_OPTIONS,
  InvoiceLanguageSelect,
  invoiceLanguageDeservesExplicitChoice,
  invoiceLanguageForCreate,
} from '@/components/InvoiceLanguageSelect'
import { OnboardingStep } from '@/features/onboarding/OnboardingStep'
import { AccountingCurrencySelect } from '@/features/onboarding/accountingCurrencySelect'
import { useIsCloud } from '@/hooks/useIsCloud'
import { buildSyncParam } from '@/hooks/useSyncQueries'
import { useZodForm } from '@/hooks/useZodForm'
import { schemas } from '@/lib/schemas'
import { createOrganization } from '@/rpc/api/organizations/v1/organizations-OrganizationsService_connectquery'
import { TenantEnvironmentEnum } from '@/rpc/api/tenants/v1/models_pb'

const getBrowserLocale = (): string | undefined => navigator.language || navigator.languages?.[0]

const getBrowserCountryCode = (): string | undefined => {
  const locale = getBrowserLocale()
  if (!locale) return undefined
  // Extract country from locale like "en-US" -> "US", "fr-FR" -> "FR"
  const parts = locale.split('-')
  return parts.length > 1 ? parts[1].toUpperCase() : undefined
}

/**
 * The language half of the browser locale, which the country derivation above discards.
 *
 * It is the best signal available at signup for the countries where the country alone
 * does not settle the language: a Walloon arriving with `fr-BE` has already told us they
 * work in French, and defaulting them to Dutch — which `countries.json` does for every
 * Belgian entity — is exactly the guess Belgian language law punishes. Only a seed: the
 * operator sees it in the field and can change it before submitting.
 */
const getBrowserLanguageDefault = (): string | undefined => {
  const locale = getBrowserLocale()
  if (!locale) return undefined
  const language = locale.split('-')[0]?.toLowerCase()
  return INVOICE_LANGUAGE_OPTIONS.find(
    option => option.value !== INVOICE_LANGUAGE_DEFAULT && option.value.startsWith(`${language}-`)
  )?.value
}

/**
 * The organization's details and its creation. In the onboarding it is the workspace step; on its
 * own (`standalone`, "New organization" from the app) it is a page of its own, with Cancel
 * returning to where you were.
 */
export const OrganizationOnboardingForm = ({
  standalone = false,
  onCancel,
}: {
  standalone?: boolean
  onCancel?: () => void
} = {}) => {
  const navigate = useNavigate()
  const isCloud = useIsCloud()

  const methods = useZodForm({
    schema: schemas.organizations.organizationOnboardingSchema,
    defaultValues: {
      country: getBrowserCountryCode(),
      invoicingLanguage: getBrowserLanguageDefault() ?? INVOICE_LANGUAGE_DEFAULT,
    },
    mode: 'onSubmit',
  })

  const country = useWatch({ control: methods.control, name: 'country' })
  const askForLanguage = invoiceLanguageDeservesExplicitChoice(country)

  const createOrganizationMut = useMutation(createOrganization, {
    onSuccess: async res => {
      if (res.organization) {
        // Self-hosted signup seeds no sandbox: the demo data is offered as a last step.
        const offerDemoData =
          isCloud === false &&
          !res.organization.tenants.some(t => t.environment === TenantEnvironmentEnum.SANDBOX)
        // Full page navigation to clear React Query cache — org-scoped queries
        // (like listTenants) use the x-md-context header for context, not request params,
        // so their cache keys are identical across orgs.
        window.location.href = offerDemoData
          ? `/onboarding/demo/${res.organization.slug}`
          : `/${res.organization.slug}?${buildSyncParam('stats')}`
      }
    },
    onError: error =>
      toast.error(
        (error instanceof ConnectError && error.rawMessage) ||
          'The organization could not be created'
      ),
  })

  const onSubmit = async (
    data: z.infer<typeof schemas.organizations.organizationOnboardingSchema>
  ) => {
    await createOrganizationMut
      .mutateAsync({
        country: data.country,
        tradeName: data.tradeName,
        invoicingLanguage: invoiceLanguageDeservesExplicitChoice(data.country)
          ? invoiceLanguageForCreate(data.invoicingLanguage)
          : undefined,
      })
      .catch(() => undefined)
  }

  return (
    <Form {...methods}>
      <form onSubmit={methods.handleSubmit(onSubmit)} className="flex flex-1 flex-col">
        <OnboardingStep
          // In the onboarding, Back reopens the saved profile to change it (its page otherwise
          // moves straight on); on its own, Cancel returns to where you were.
          footer={
            standalone ? (
              <Button
                type="button"
                variant="ghost"
                size="sm"
                onClick={onCancel}
                className="text-muted-foreground"
              >
                Cancel
              </Button>
            ) : (
              <Button
                type="button"
                variant="ghost"
                size="sm"
                hasIcon
                onClick={() => navigate('/onboarding/user?edit=1')}
                className="text-muted-foreground"
              >
                <ArrowLeft className="size-3.5" />
                Back
              </Button>
            )
          }
          title={standalone ? 'New organization' : 'Create your workspace'}
          description={
            standalone
              ? 'A separate company, with its own tenants, members and billing.'
              : "Tell us about your company. We'll use it to set up your billing."
          }
          actions={
            <Button
              variant="primary"
              type="submit"
              hasIcon={createOrganizationMut.isPending}
              disabled={!methods.formState.isValid || createOrganizationMut.isPending}
            >
              {createOrganizationMut.isPending && <Spinner />}
              {standalone ? 'Create organization' : 'Create my organization'}
            </Button>
          }
        >
          <div>
            <InputFormField
              name="tradeName"
              label="Company trade name"
              control={methods.control}
              placeholder="Acme Inc."
              autoFocus
            />
          </div>

          <div className="grid grid-cols-2 gap-3">
            <CountrySelect
              name="country"
              label="Incorporation country"
              control={methods.control}
              placeholder="Select"
            />

            <div>
              <FieldLabel>Accounting currency</FieldLabel>
              <AccountingCurrencySelect methods={methods} />
            </div>

            {/* Only where the country cannot settle it. Seeded from the browser locale,
                which is usually right and always changeable. */}
            {askForLanguage && (
              <div className="col-span-2">
                <InvoiceLanguageSelect
                  name="invoicingLanguage"
                  label="Invoice language"
                  control={methods.control}
                />
              </div>
            )}
          </div>
        </OnboardingStep>
      </form>
    </Form>
  )
}
