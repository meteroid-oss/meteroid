import { useMutation } from '@connectrpc/connect-query'
import {
  Button,
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Form,
  InputFormField,
  SelectFormField,
  SelectItem,
  Spinner,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { useEffect, useMemo, useState } from 'react'
import { useWatch } from 'react-hook-form'
import { useNavigate, useParams } from 'react-router'
import { toast } from 'sonner'
import { z } from 'zod'

import { slotItems, useVisibleItems } from '@/edition'
import { entitlementCodes, useEntitlement, useFeaturesQuery } from '@/hooks/useEntitlement'
import { useIsCloud } from '@/hooks/useIsCloud'
import { buildSyncParam } from '@/hooks/useSyncQueries'
import { Methods, useZodForm } from '@/hooks/useZodForm'
import { useQuery } from '@/lib/connectrpc'
import { TenantEnvironmentEnum } from '@/rpc/api/tenants/v1/models_pb'
import { createTenant, listTenants } from '@/rpc/api/tenants/v1/tenants-TenantsService_connectquery'
import { SandboxPreset } from '@/rpc/api/tenants/v1/tenants_pb'

const tenantSchema = z.object({
  name: z.string().min(3).max(50),
  environment: z.string().transform((val: string, ctx) => {
    try {
      return Number(val) as TenantEnvironmentEnum
    } catch (error) {
      ctx.addIssue({
        code: z.ZodIssueCode.custom,
        message: 'Invalid environment',
        path: ['environment'],
      })
    }
  }),
  // A core preset's number, or `template:<code>` for one an edition adds.
  sandboxPreset: z.string(),
})

type TenantForm = Methods<typeof tenantSchema>

const environmentPlaceholders: Record<TenantEnvironmentEnum, string> = {
  [TenantEnvironmentEnum.PRODUCTION]: 'Production',
  [TenantEnvironmentEnum.DEVELOPMENT]: 'Development',
  [TenantEnvironmentEnum.SANDBOX]: 'Sandbox',
  [TenantEnvironmentEnum.STAGING]: 'Staging',
  [TenantEnvironmentEnum.QA]: 'QA',
  [TenantEnvironmentEnum.DEMO]: 'Demo',
}

const sandboxPresetLabels: Record<SandboxPreset, string> = {
  [SandboxPreset.DEFAULT]: 'Team collaboration SaaS',
  [SandboxPreset.AI_CREDITS]: 'AI API with prepaid credits (live usage)',
  [SandboxPreset.CURRENCIES_AND_COUPONS]: 'Plans in three currencies, with coupons',
}

const TEMPLATE = 'template:'

// The selects hold the enums as strings; the schema turns them back into numbers.
const DEFAULT_VALUES = {
  name: '',
  environment: `${TenantEnvironmentEnum.DEVELOPMENT}` as unknown as TenantEnvironmentEnum,
  sandboxPreset: `${SandboxPreset.DEFAULT}`,
}

/**
 * The new-tenant form's state and submit: creates the tenant and opens it. Shared by the
 * modal (from the tenant menu) and the page an organization without tenants lands on.
 */
export const useCreateTenantForm = ({ onCreated }: { onCreated?: () => void } = {}) => {
  const { organizationSlug } = useParams()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const [error, setError] = useState<string | null>(null)

  // Validated as it is typed, so Create enables without leaving the name field first.
  const methods = useZodForm({
    schema: tenantSchema,
    defaultValues: DEFAULT_VALUES,
    mode: 'onChange',
  })

  const mutation = useMutation(createTenant, {
    onSuccess: ({ tenant }) => {
      toast.success(`Tenant ${tenant?.name ? `“${tenant.name}” ` : ''}created`)
    },
    onError: error => {
      toast.error('Failed to create tenant: ' + error.rawMessage)
      setError(error.rawMessage)
    },
  })

  const submit = methods.handleSubmit(async values => {
    setError(null)
    const result = await mutation
      .mutateAsync({
        name: values.name,
        environment: values.environment,
        ...(values.sandboxPreset.startsWith(TEMPLATE)
          ? { sandboxTemplate: values.sandboxPreset.slice(TEMPLATE.length) }
          : { sandboxPreset: Number(values.sandboxPreset) as SandboxPreset }),
      })
      .catch(() => undefined)
    if (!result?.tenant) return
    onCreated?.()
    // Same as switching tenants from the sidebar: drop the current tenant's cached data.
    queryClient.invalidateQueries()
    // A sandbox's example data is still being generated: have the dashboard refresh its stats.
    const isSandbox = values.environment === TenantEnvironmentEnum.SANDBOX
    const queryParam = isSandbox ? `?${buildSyncParam('stats')}` : ''
    navigate(`/${organizationSlug}/${result.tenant.slug}${queryParam}`)
  })

  const reset = () => {
    methods.reset(DEFAULT_VALUES)
    setError(null)
  }

  return { methods, submit, reset, error, isPending: mutation.isPending }
}

/** Name, environment and, for a sandbox, its example data. */
export const CreateTenantFields = ({ methods }: { methods: TenantForm }) => {
  const environment = useWatch({ control: methods.control, name: 'environment' })
  const sandboxPreset = useWatch({ control: methods.control, name: 'sandboxPreset' })
  const isSandbox = Number(environment) === TenantEnvironmentEnum.SANDBOX

  const features = useFeaturesQuery().data
  const tenants = useQuery(listTenants).data?.tenants
  const productionCount =
    tenants?.filter(t => t.environment === TenantEnvironmentEnum.PRODUCTION).length ?? 0
  const isCloud = useIsCloud()
  // On Cloud, the first Production tenant comes from go-live, with its subscription.
  const canCreateProduction =
    features !== undefined &&
    (productionCount > 0 || isCloud === false) &&
    (features.productionTenantLimit === undefined ||
      productionCount < features.productionTenantLimit)
  const isProduction = Number(environment) === TenantEnvironmentEnum.PRODUCTION

  const adminSandboxes = useEntitlement(entitlementCodes.ADMIN_SANDBOXES)
  const stagingEnvironments = useEntitlement(entitlementCodes.STAGING_ENVIRONMENTS)
  // Without the gate, one sandbox of the default example: made again once deleted.
  const holdsASandbox = tenants?.some(t => t.environment === TenantEnvironmentEnum.SANDBOX) ?? true
  const canCreateSandbox = adminSandboxes || !holdsASandbox
  const templates = useVisibleItems(slotItems('tenantCreate.sandboxTemplates'), undefined)
  const examples = useMemo(() => {
    const editionDefault = templates.find(t => t.isDefault)?.label
    return [
      ...[
        SandboxPreset.DEFAULT,
        ...(adminSandboxes ? [SandboxPreset.CURRENCIES_AND_COUPONS, SandboxPreset.AI_CREDITS] : []),
      ].map(preset => ({
        value: `${preset}`,
        label:
          preset === SandboxPreset.DEFAULT && editionDefault
            ? editionDefault
            : sandboxPresetLabels[preset],
      })),
      ...(adminSandboxes ? templates : [])
        .filter(t => !t.isDefault)
        .map(t => ({ value: `${TEMPLATE}${t.code}`, label: t.label })),
    ]
  }, [adminSandboxes, templates])
  useEffect(() => {
    if (!examples.some(example => example.value === sandboxPreset)) {
      methods.setValue('sandboxPreset', `${SandboxPreset.DEFAULT}`, {
        shouldValidate: true,
      })
    }
  }, [examples, sandboxPreset, methods])

  return (
    <div className="w-full space-y-4">
      <InputFormField
        label="Tenant name"
        name="name"
        type="text"
        autoFocus
        placeholder={
          environmentPlaceholders[Number(environment) as TenantEnvironmentEnum] ?? 'Sandbox'
        }
        control={methods.control}
      />

      <div className="space-y-1.5">
        <SelectFormField
          name="environment"
          label="Environment"
          control={methods.control}
          placeholder="Select an environment"
        >
          {canCreateProduction && (
            <SelectItem value={`${TenantEnvironmentEnum.PRODUCTION}`}>Production</SelectItem>
          )}
          <SelectItem value={`${TenantEnvironmentEnum.DEVELOPMENT}`}>Development</SelectItem>
          {canCreateSandbox && (
            <SelectItem value={`${TenantEnvironmentEnum.SANDBOX}`}>Sandbox (with data)</SelectItem>
          )}
          {stagingEnvironments && (
            <>
              <SelectItem value={`${TenantEnvironmentEnum.STAGING}`}>Staging</SelectItem>
              <SelectItem value={`${TenantEnvironmentEnum.QA}`}>QA</SelectItem>
            </>
          )}
        </SelectFormField>
        <p className="text-xs text-muted-foreground">
          {isProduction
            ? 'A Production tenant bills your customers for real and sends them their emails.'
            : 'Customer emails start in Test mode: only your team receives them. You can change this in Customer emails.'}
        </p>
      </div>

      {isSandbox && (
        <SelectFormField
          name="sandboxPreset"
          label="Example data"
          control={methods.control}
          placeholder="Select an example"
        >
          {examples.map(example => (
            <SelectItem key={example.value} value={example.value}>
              {example.label}
            </SelectItem>
          ))}
        </SelectFormField>
      )}
    </div>
  )
}

interface CreateTenantModalProps {
  open: boolean
  onOpenChange: (open: boolean) => void
}

export const CreateTenantModal = ({ open, onOpenChange }: CreateTenantModalProps) => {
  const close = () => {
    onOpenChange(false)
    reset()
  }

  // On success the modal closes before the new tenant opens; the toast confirms it.
  const { methods, submit, reset, error, isPending } = useCreateTenantForm({ onCreated: close })

  return (
    <Dialog open={open} onOpenChange={next => !next && close()}>
      <DialogContent size="md" aria-describedby={undefined}>
        <Form {...methods}>
          {/* A real form, so Enter in the name field creates the tenant. */}
          <form
            className="grid gap-4"
            onSubmit={event => {
              event.preventDefault()
              submit()
            }}
          >
            <DialogHeader>
              <DialogTitle>New tenant</DialogTitle>
            </DialogHeader>
            <div>
              <CreateTenantFields methods={methods} />
              {error && <div className="pt-3 text-xs text-destructive">{error}</div>}
            </div>
            <DialogFooter>
              <Button type="button" variant="outline" onClick={close} disabled={isPending}>
                Cancel
              </Button>
              <Button
                type="submit"
                hasIcon={isPending}
                disabled={!methods.formState.isValid || isPending}
              >
                {isPending && <Spinner />}
                Create tenant
              </Button>
            </DialogFooter>
          </form>
        </Form>
      </DialogContent>
    </Dialog>
  )
}
