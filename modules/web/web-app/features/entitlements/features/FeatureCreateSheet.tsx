import { ConnectError } from '@connectrpc/connect'
import { createConnectQueryKey, skipToken, useMutation } from '@connectrpc/connect-query'
import {
  Alert,
  AlertDescription,
  Button,
  Form,
  GenericFormField,
  InputFormField,
  SelectFormField,
  SelectItem,
  Sheet,
  SheetContent,
  SheetFooter,
  SheetHeader,
  SheetTitle,
  SwitchFormField,
  TextareaFormField,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { InfoIcon } from 'lucide-react'
import { useEffect, useState } from 'react'
import { useWatch } from 'react-hook-form'
import { Link, useNavigate } from 'react-router'
import { z } from 'zod'

import ConfirmationModal from '@/components/ConfirmationModal'
import { type ChoiceCardOption, ChoiceCardsFormField, ValuesTagInput } from '@/components/form'
import { useModule } from '@/edition'
import {
  CustomPropertiesFields,
  parseCustomProperties,
  serializeCustomProperties,
} from '@/features/customproperties/CustomPropertiesFields'
import { PolicyFields } from '@/features/entitlements/PolicyFields'
import { featureErrorField } from '@/features/entitlements/features/featureErrors'
import { KIND_ICON, KIND_NAME, type KindKey } from '@/features/entitlements/features/featureKind'
import {
  type LimitCounting,
  type PolicyDefaults,
  policyFromForm,
  policySchema,
  policyToForm,
} from '@/features/entitlements/model'
import {
  FEATURE_CODE_CHARSET_MESSAGE,
  FEATURE_CODE_LENGTH_MESSAGE,
  FEATURE_CODE_MAX_LENGTH,
  FEATURE_CODE_REGEX,
  slugifyCode,
} from '@/features/entitlements/utils'
import { TypeSelect } from '@/features/resources/TypeSelect'
import { lower, useResourceTypes } from '@/features/resources/hooks'
import { PlanLockChip } from '@/features/settings/components/PlanLockChip'
import { useBasePath } from '@/hooks/useBasePath'
import { entitlementCodes, useEntitlement } from '@/hooks/useEntitlement'
import { useZodForm } from '@/hooks/useZodForm'
import { useQuery } from '@/lib/connectrpc'
import { rpcErrorMessage } from '@/lib/rpcError'
import {
  getBillableMetric,
  listBillableMetrics,
} from '@/rpc/api/billablemetrics/v1/billablemetrics-BillableMetricsService_connectquery'
import { listCreditUnits } from '@/rpc/api/creditunits/v1/creditunits-CreditUnitsService_connectquery'
import { listCustomPropertyDefinitions } from '@/rpc/api/customproperties/v1/customproperties-CustomPropertiesService_connectquery'
import { CustomPropertyEntityType } from '@/rpc/api/customproperties/v1/models_pb'
import {
  createFeature,
  listEntitlementsByFeature,
  updateFeature,
} from '@/rpc/api/entitlements/v1/entitlements-EntitlementsService_connectquery'
import {
  type Feature,
  FeatureKind,
  FeatureValueType,
  LimitCountedBy,
} from '@/rpc/api/entitlements/v1/models_pb'
import { getPlanVersionCreditRules } from '@/rpc/api/plans/v1/plans-PlansService_connectquery'
import { listProducts } from '@/rpc/api/products/v1/products-ProductsService_connectquery'
import { listCustomerWallets } from '@/rpc/api/wallets/v1/wallets-WalletsService_connectquery'

const KINDS = ['BOOLEAN', 'VALUE', 'LIMIT'] as const
const GLOBAL = '__global__'
const VALUE_TYPES = ['NUMBER', 'TEXT', 'SELECT', 'JSON'] as const
const VALUE_TYPE_LABEL: Record<(typeof VALUE_TYPES)[number], string> = {
  NUMBER: 'Number',
  TEXT: 'Text',
  SELECT: 'Select',
  JSON: 'JSON',
}

// What each type of feature means, with an example a SaaS team recognises.
const KIND_LABEL: Record<KindKey, string> = {
  BOOLEAN: KIND_NAME.BOOLEAN,
  VALUE: KIND_NAME.VALUE,
  LIMIT: 'Usage limit',
}
// Short and about as long as each other, so the cards wrap to the same height.
const KIND_HINT: Record<KindKey, string> = {
  BOOLEAN: 'Included or not, like SSO.',
  VALUE: 'Set per plan, like a support tier.',
  LIMIT: 'A cap, like 10 projects.',
}

const KIND_OPTIONS: ChoiceCardOption<KindKey>[] = KINDS.map(kind => {
  const Icon = KIND_ICON[kind]
  return {
    value: kind,
    label: KIND_LABEL[kind],
    hint: KIND_HINT[kind],
    // Coloured by its tile (mt-choice-icon), which lights up when chosen.
    icon: <Icon />,
  }
})

const COUNTED_BY = ['EVENTS', 'APP', 'CREDITS'] as const
type CountedBy = (typeof COUNTED_BY)[number]

const COUNTED_BY_OPTIONS: ChoiceCardOption<CountedBy>[] = [
  {
    value: 'EVENTS',
    label: 'From usage events',
    hint: 'Meteroid counts it from the events you already send.',
  },
  {
    value: 'APP',
    label: 'By your app',
    hint: 'Your app sends the current count with each check.',
  },
  {
    value: 'CREDITS',
    label: 'From credits',
    hint: "The customer's balance in a credit unit.",
  },
]

const COUNTING: Record<CountedBy, LimitCounting> = {
  EVENTS: 'events',
  APP: 'app',
  CREDITS: 'credits',
}

const countedByOf = (f?: Feature): CountedBy =>
  f?.limit?.countedBy === LimitCountedBy.APP
    ? 'APP'
    : f?.limit?.countedBy === LimitCountedBy.CREDITS
      ? 'CREDITS'
      : 'EVENTS'

const schema = z
  .object({
    name: z.string().min(1, 'Required'),
    code: z
      .string()
      .min(1, 'Required')
      .max(FEATURE_CODE_MAX_LENGTH, FEATURE_CODE_LENGTH_MESSAGE)
      .regex(FEATURE_CODE_REGEX, FEATURE_CODE_CHARSET_MESSAGE),
    description: z.string().optional(),
    productId: z.string().optional(),
    group: z.string().max(64, 'At most 64 characters'),
    kind: z.enum(KINDS),
    valueType: z.enum(VALUE_TYPES),
    higherIsBetter: z.boolean(),
    options: z.array(z.string()),
    ordered: z.boolean(),
    countedBy: z.enum(COUNTED_BY),
    metricId: z.string().optional(),
    creditUnitId: z.string().optional(),
    unit: z.string().optional(),
    levelTypeId: z.string().optional(),
    policy: policySchema,
    customProperties: z.record(z.string(), z.unknown()).optional(),
  })
  .refine(d => d.kind !== 'LIMIT' || d.countedBy !== 'EVENTS' || !!d.metricId, {
    message: 'Pick the metric that counts it',
    path: ['metricId'],
  })
  .refine(d => d.kind !== 'LIMIT' || d.countedBy !== 'CREDITS' || !!d.creditUnitId, {
    message: 'Pick the credit unit',
    path: ['creditUnitId'],
  })
  .refine(d => d.kind !== 'VALUE' || d.valueType !== 'SELECT' || d.options.length > 0, {
    message: 'Add at least one option',
    path: ['options'],
  })

type FormData = z.infer<typeof schema>

const toForm = (
  f: Feature | undefined,
  productId: string | undefined,
  defaults: PolicyDefaults
): FormData => ({
  name: f?.name ?? '',
  code: f?.code ?? '',
  description: f?.description ?? '',
  productId: f?.product?.id ?? productId ?? '',
  group: f?.group ?? '',
  kind:
    f && f.kind !== FeatureKind.UNSPECIFIED ? (FeatureKind[f.kind] as FormData['kind']) : 'BOOLEAN',
  valueType:
    f?.value && f.value.type !== FeatureValueType.UNSPECIFIED
      ? (FeatureValueType[f.value.type] as FormData['valueType'])
      : 'NUMBER',
  higherIsBetter: f?.value?.higherIsBetter ?? true,
  options: f?.value?.options ?? [],
  ordered: f?.value?.ordered ?? false,
  countedBy: countedByOf(f),
  metricId: f?.limit?.metricId ?? '',
  creditUnitId: f?.limit?.creditUnitId ?? '',
  unit: f?.unit ?? '',
  levelTypeId: f?.levelResourceTypeId,
  policy: policyToForm(f?.policy, COUNTING[countedByOf(f)], defaults),
  customProperties: parseCustomProperties(f?.customProperties),
})

// Empty in any form ('' / undefined / null) is the same: a control reporting '' for an untouched
// field is no change. Arrays and objects compare their contents.
const isBlank = (v: unknown) => v === '' || v === undefined || v === null
const sameValue = (a: unknown, b: unknown): boolean => {
  if (isBlank(a) && isBlank(b)) return true
  if (Array.isArray(a) && Array.isArray(b))
    return a.length === b.length && a.every((x, i) => sameValue(x, b[i]))
  if (a && b && typeof a === 'object' && typeof b === 'object') {
    const keys = new Set([...Object.keys(a), ...Object.keys(b)])
    return [...keys].every(k =>
      sameValue((a as Record<string, unknown>)[k], (b as Record<string, unknown>)[k])
    )
  }
  return a === b
}

/** Counted from a credit balance: the unit is the credit unit, it applies per customer. */
const isCredits = (d: Pick<FormData, 'kind' | 'countedBy'>) =>
  d.kind === 'LIMIT' && d.countedBy === 'CREDITS'

const hasUnit = (d: Pick<FormData, 'kind' | 'valueType' | 'countedBy'>) =>
  (d.kind === 'LIMIT' && !isCredits(d)) || (d.kind === 'VALUE' && d.valueType === 'NUMBER')

interface Props {
  feature?: Feature
  initialProductId?: string
  onClose?: (saved?: Feature) => void
}

export const FeatureCreateSheet = ({ feature, initialProductId, onClose }: Props) => {
  const navigate = useNavigate()
  const basePath = useBasePath()
  const queryClient = useQueryClient()
  const isEdit = !!feature
  const { byId: typesById, hasTypes } = useResourceTypes()
  const [confirmingClose, setConfirmingClose] = useState(false)

  const metrics =
    useQuery(listBillableMetrics, { pagination: { page: 0, perPage: 200 } }).data
      ?.billableMetrics ?? []
  const products =
    useQuery(listProducts, { pagination: { page: 0, perPage: 200 } }).data?.products ?? []
  const creditPricing = useEntitlement(entitlementCodes.CREDIT_PRICING)
  // Denying access at zero balance is a usage control: without the module, a credit limit allows overage.
  const policyDefaults: PolicyDefaults = { creditDeny: useModule('usage-controls') !== undefined }
  const editingCredits = countedByOf(feature) === 'CREDITS' && feature?.kind === FeatureKind.LIMIT
  const countedByOptions = isEdit
    ? COUNTED_BY_OPTIONS.filter(o => o.value !== 'CREDITS' || editingCredits)
    : COUNTED_BY_OPTIONS.map(o =>
        o.value === 'CREDITS' && !creditPricing
          ? { ...o, disabled: true, badge: <PlanLockChip /> }
          : o
      )
  const hasCustomProperties =
    (useQuery(listCustomPropertyDefinitions, {
      entityType: CustomPropertyEntityType.FEATURE,
      includeArchived: false,
    }).data?.definitions.length ?? 0) > 0

  // Errors show from the first save on, then follow each change: an empty field you left is no
  // mistake yet.
  const form = useZodForm({
    schema,
    defaultValues: toForm(feature, initialProductId, policyDefaults),
    mode: 'onSubmit',
    reValidateMode: 'onChange',
  })
  const { isDirty, dirtyFields } = form.formState
  const d = useWatch({ control: form.control }) as FormData
  const credits = isCredits(d)
  const creditUnits = (
    useQuery(listCreditUnits, { includeArchived: true }, { enabled: credits }).data?.units ?? []
  ).filter(u => !u.archived || u.id === feature?.limit?.creditUnitId)
  useEffect(() => {
    if (!isEdit && !form.formState.dirtyFields.code)
      form.setValue('code', slugifyCode(d.name ?? ''))
  }, [d.name]) // eslint-disable-line react-hooks/exhaustive-deps
  const type = d.levelTypeId ? typesById.get(d.levelTypeId) : undefined

  // A per-type limit from events needs a metric attributed to that type.
  const metricQuery = useQuery(
    getBillableMetric,
    d.kind === 'LIMIT' && d.countedBy === 'EVENTS' && d.metricId ? { id: d.metricId } : skipToken
  )
  const metric = metricQuery.data?.billableMetric
  const metricPending =
    !!d.levelTypeId &&
    d.kind === 'LIMIT' &&
    d.countedBy === 'EVENTS' &&
    !!d.metricId &&
    metricQuery.isPending
  const misattributed =
    !!type &&
    d.kind === 'LIMIT' &&
    d.countedBy === 'EVENTS' &&
    !!metric &&
    metric.attributedTo?.resourceTypeId !== type.id

  // A feature with entitlements keeps its level: they were written for it.
  const levelChanged = !!feature && (d.levelTypeId ?? '') !== (feature.levelResourceTypeId ?? '')
  const blockingQuery = useQuery(
    listEntitlementsByFeature,
    feature && levelChanged ? { featureId: feature.id } : skipToken
  )
  const blocking = blockingQuery.data?.entitlements
  const blockingPending = levelChanged && blockingQuery.isPending
  const blockingCount = levelChanged ? (blocking?.length ?? 0) : 0
  const blocked = blockingCount > 0
  const guarded = misattributed || metricPending || blocked || blockingPending

  const close = (saved?: Feature) => {
    if (onClose) onClose(saved)
    else navigate(saved && !isEdit ? `../${saved.id}` : '..')
  }
  // Asks first only when something was entered: compared with the values the sheet opened with,
  // not `isDirty`, which a control setting '' on an untouched field already trips.
  const [initialValues] = useState(() => toForm(feature, initialProductId, policyDefaults))
  const safeClose = () =>
    isDirty && !sameValue(form.getValues(), initialValues) ? setConfirmingClose(true) : close()

  const done = (saved?: Feature) => {
    queryClient.invalidateQueries({
      queryKey: createConnectQueryKey({ schema: createFeature.parent, cardinality: undefined }),
    })
    // A credit limit's choice at the limit is the rule in effect for its unit, on plans and wallets.
    if (saved && countedByOf(saved) === 'CREDITS') {
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: getPlanVersionCreditRules,
          cardinality: undefined,
        }),
      })
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: listCustomerWallets.parent,
          cardinality: undefined,
        }),
      })
    }
    close(saved)
  }
  const failed = (e: ConnectError) =>
    form.setError(featureErrorField(e), {
      message: rpcErrorMessage(e, e.message),
    })
  const createMutation = useMutation(createFeature, {
    onSuccess: r => done(r.feature),
    onError: failed,
  })
  const updateMutation = useMutation(updateFeature, {
    onSuccess: r => done(r.feature),
    onError: failed,
  })

  const onSubmit = form.handleSubmit(data => {
    if (guarded) return
    const creditCounted = isCredits(data)
    // An edit sends a credit limit's choice only when changed: the server checks it against the
    // other features counted from the unit.
    const policy =
      data.kind === 'LIMIT' && !(feature && creditCounted && !dirtyFields.policy)
        ? policyFromForm(data.policy, COUNTING[data.countedBy])
        : undefined
    const unit = hasUnit(data) ? data.unit?.trim() || undefined : undefined
    const levelTypeId = creditCounted ? undefined : data.levelTypeId
    const productId = data.productId === GLOBAL ? undefined : data.productId || undefined
    if (feature)
      return updateMutation.mutate({
        id: feature.id,
        name: data.name,
        description: data.description,
        productId,
        clearProductId: !productId && !!feature.product,
        // Empty clears it.
        group: data.group.trim() === (feature.group ?? '') ? undefined : data.group.trim(),
        unit,
        clearUnit: !unit && !!feature.unit && !creditCounted,
        levelResourceTypeId: levelTypeId,
        clearLevelResourceTypeId: !levelTypeId && !!feature.levelResourceTypeId,
        policy,
        higherIsBetter:
          data.kind === 'VALUE' && data.valueType === 'NUMBER' ? data.higherIsBetter : undefined,
        selectOrdered:
          data.kind === 'VALUE' && data.valueType === 'SELECT' ? data.ordered : undefined,
        configOptions: data.options,
        updateConfigOptions: data.kind === 'VALUE' && data.valueType === 'SELECT',
        // Replaces the whole bag when set, so it's sent only once edited.
        customProperties: sameValue(data.customProperties, initialValues.customProperties)
          ? undefined
          : (serializeCustomProperties(data.customProperties) ?? '{}'),
      })
    createMutation.mutate({
      name: data.name,
      code: data.code,
      description: data.description,
      productId,
      group: data.group.trim() || undefined,
      kind: FeatureKind[data.kind],
      value:
        data.kind === 'VALUE'
          ? {
              type: FeatureValueType[data.valueType],
              higherIsBetter: data.valueType === 'NUMBER' ? data.higherIsBetter : undefined,
              options: data.valueType === 'SELECT' ? data.options : [],
              ordered: data.valueType === 'SELECT' && data.ordered,
            }
          : undefined,
      limit:
        data.kind === 'LIMIT'
          ? {
              countedBy: LimitCountedBy[data.countedBy],
              metricId: data.countedBy === 'EVENTS' ? data.metricId : undefined,
              creditUnitId: data.countedBy === 'CREDITS' ? data.creditUnitId : undefined,
            }
          : undefined,
      unit,
      levelResourceTypeId: levelTypeId,
      policy,
      customProperties: serializeCustomProperties(data.customProperties),
    })
  })

  const saving = createMutation.isPending || updateMutation.isPending

  return (
    <>
      <Sheet open onOpenChange={safeClose}>
        <SheetContent size="xlarge" className="p-0 sm:max-w-[700px]">
          <Form {...form}>
            <form onSubmit={onSubmit} className="flex h-full w-full flex-col">
              <SheetHeader className="border-b-[0.5px] border-foreground/[0.102] px-6 pb-4 pt-4">
                <SheetTitle>{feature ? `Edit ${feature.name}` : 'New feature'}</SheetTitle>
              </SheetHeader>

              {/* The form on the left, its sections split by 0.5px rules; the code it makes in a
                  right rail on a slightly lighter surface, which stays put while the form scrolls. */}
              <div className="flex min-h-0 flex-1">
                <div className="min-w-0 flex-1 overflow-y-auto">
                  <div className="flex flex-col divide-y-[0.5px] divide-foreground/[0.102]">
                    <section className="space-y-4 px-6 py-5">
                      <div className="grid gap-4 sm:grid-cols-2">
                        <InputFormField
                          name="name"
                          label="Name"
                          placeholder="e.g. Projects"
                          control={form.control}
                        />
                        <InputFormField
                          name="code"
                          label="Code"
                          className="font-mono"
                          disabled={isEdit}
                          control={form.control}
                          labelTooltip={
                            <InfoTooltip>
                              What your code checks. Can’t be changed later.
                            </InfoTooltip>
                          }
                        />
                      </div>
                      <TextareaFormField
                        name="description"
                        label="Description (optional)"
                        rows={2}
                        control={form.control}
                      />
                      <SelectFormField
                        name="productId"
                        label="Product"
                        control={form.control}
                        placeholder="All products"
                      >
                        <SelectItem value={GLOBAL}>All products</SelectItem>
                        {products.map(p => (
                          <SelectItem key={p.id} value={p.id}>
                            {p.name}
                          </SelectItem>
                        ))}
                      </SelectFormField>
                      <InputFormField
                        name="group"
                        label="Group (optional)"
                        placeholder="e.g. SQL limits"
                        control={form.control}
                      />
                    </section>

                    <section className="space-y-4 px-6 py-5">
                      <ChoiceCardsFormField
                        name="kind"
                        label="Feature type"
                        control={form.control}
                        columns={3}
                        disabled={isEdit}
                        options={KIND_OPTIONS}
                      />
                    </section>

                    {d.kind === 'VALUE' && (
                      <section className="space-y-4 px-6 py-5">
                        <h3 className="text-sm font-semibold">Value</h3>
                        <div className="grid gap-4 sm:grid-cols-2">
                          <SelectFormField
                            name="valueType"
                            label="Type"
                            control={form.control}
                            disabled={isEdit}
                          >
                            {VALUE_TYPES.map(v => (
                              <SelectItem key={v} value={v}>
                                {VALUE_TYPE_LABEL[v]}
                              </SelectItem>
                            ))}
                          </SelectFormField>
                          {d.valueType === 'NUMBER' && (
                            <InputFormField
                              name="unit"
                              label="Unit"
                              placeholder="e.g. days"
                              control={form.control}
                            />
                          )}
                        </div>
                        {d.valueType === 'NUMBER' && (
                          <SwitchFormField
                            name="higherIsBetter"
                            label="Higher is better"
                            control={form.control}
                            containerClassName="py-0"
                          />
                        )}
                        {d.valueType === 'SELECT' && (
                          <>
                            <GenericFormField
                              name="options"
                              label={d.ordered ? 'Options (lowest first)' : 'Options'}
                              control={form.control}
                              render={({ field }) => (
                                <ValuesTagInput value={field.value} onChange={field.onChange} />
                              )}
                            />
                            <SwitchFormField
                              name="ordered"
                              label="Ordered"
                              control={form.control}
                              containerClassName="py-0"
                            />
                          </>
                        )}
                      </section>
                    )}

                    {d.kind === 'LIMIT' && (
                      <section className="space-y-4 px-6 py-5">
                        <h3 className="text-sm font-semibold">Limit</h3>
                        {!credits && (
                          <InputFormField
                            name="unit"
                            label="Unit"
                            placeholder="e.g. projects"
                            control={form.control}
                            containerClassName="sm:max-w-xs"
                          />
                        )}
                        <ChoiceCardsFormField
                          name="countedBy"
                          label="How usage is counted"
                          control={form.control}
                          columns={countedByOptions.length === 3 ? 3 : 2}
                          disabled={isEdit}
                          options={countedByOptions}
                          onValueChange={v => {
                            form.setValue(
                              'policy',
                              policyToForm(undefined, COUNTING[v], policyDefaults),
                              {
                                shouldDirty: true,
                              }
                            )
                            if (v === 'CREDITS')
                              form.setValue('levelTypeId', undefined, { shouldDirty: true })
                          }}
                        />
                        {credits && (
                          <SelectFormField
                            name="creditUnitId"
                            label="Credit unit"
                            disabled={isEdit}
                            control={form.control}
                            placeholder="Select a credit unit"
                            containerClassName="sm:max-w-xs"
                            empty={creditUnits.length === 0}
                          >
                            {creditUnits.map(u => (
                              <SelectItem key={u.id} value={u.id}>
                                {u.pluralName} ({u.code})
                              </SelectItem>
                            ))}
                          </SelectFormField>
                        )}
                        {d.countedBy === 'EVENTS' && (
                          <SelectFormField
                            name="metricId"
                            label="Metric"
                            disabled={isEdit}
                            control={form.control}
                            placeholder="Select a metric"
                            containerClassName="sm:max-w-xs"
                          >
                            {metrics.map(m => (
                              <SelectItem key={m.id} value={m.id}>
                                {m.name}
                              </SelectItem>
                            ))}
                          </SelectFormField>
                        )}
                        <PolicyFields
                          name="policy"
                          counting={COUNTING[d.countedBy]}
                          creditDenyLocked={!policyDefaults.creditDeny}
                        />
                      </section>
                    )}

                    {hasTypes && !credits && (
                      <section className="space-y-4 px-6 py-5">
                        <GenericFormField
                          name="levelTypeId"
                          label="Applies per"
                          control={form.control}
                          containerClassName="sm:max-w-xs"
                          render={({ field }) => (
                            <TypeSelect value={field.value} onChange={field.onChange} />
                          )}
                        />
                        {misattributed && type && metric && (
                          <Alert variant="warning">
                            <AlertDescription className="flex flex-col gap-2">
                              <span>
                                {metric.name} isn’t attributed to {lower(type.pluralName)}.
                              </span>
                              <span className="flex flex-wrap gap-2">
                                <Button asChild size="sm" variant="outline">
                                  <Link to={`${basePath}/metrics/edit/${metric.id}`}>
                                    Attribute to {lower(type.name)}
                                  </Link>
                                </Button>
                                <Button
                                  type="button"
                                  size="sm"
                                  variant="outline"
                                  onClick={() =>
                                    form.setValue('levelTypeId', undefined, { shouldDirty: true })
                                  }
                                >
                                  Apply per customer
                                </Button>
                              </span>
                            </AlertDescription>
                          </Alert>
                        )}
                        {blocked && (
                          <Alert variant="destructive">
                            <AlertDescription>
                              Used by {blockingCount} entitlement{blockingCount > 1 ? 's' : ''}:
                              remove them to change where it applies.
                            </AlertDescription>
                          </Alert>
                        )}
                      </section>
                    )}

                    {hasCustomProperties && (
                      <section className="space-y-4 px-6 py-5">
                        <CustomPropertiesFields
                          control={form.control}
                          entityType={CustomPropertyEntityType.FEATURE}
                          titleClassName="text-sm font-semibold"
                        />
                      </section>
                    )}
                  </div>
                </div>

              </div>

              {form.formState.errors.root?.message && (
                <p className="px-6 pb-3 text-sm text-destructive">
                  {form.formState.errors.root.message}
                </p>
              )}
              <SheetFooter className="border-t-[0.5px] border-foreground/[0.102] p-3">
                <Button type="button" variant="secondary" size="sm" onClick={safeClose}>
                  Cancel
                </Button>
                <Button type="submit" variant="primary" size="sm" disabled={guarded || saving}>
                  {isEdit ? 'Save' : 'Create feature'}
                </Button>
              </SheetFooter>
            </form>
          </Form>
        </SheetContent>
      </Sheet>

      <ConfirmationModal
        visible={confirmingClose}
        danger
        header="Discard unsaved changes?"
        buttonLabel="Discard"
        onSelectCancel={() => setConfirmingClose(false)}
        onSelectConfirm={() => {
          setConfirmingClose(false)
          close()
        }}
      />
    </>
  )
}

const InfoTooltip = ({ children }: { children: React.ReactNode }) => (
  <Tooltip>
    <TooltipTrigger asChild>
      <InfoIcon className="h-3.5 w-3.5 cursor-help text-muted-foreground" />
    </TooltipTrigger>
    <TooltipContent className="max-w-72">
      {children}
    </TooltipContent>
  </Tooltip>
)
