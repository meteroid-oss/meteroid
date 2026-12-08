import { create } from '@bufbuild/protobuf';
import { Code } from '@connectrpc/connect';
import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query';
import {
  Badge,
  Button,
  GenericFormField,
  Input,
  InputFormField,
  Label,
  SelectFormField,
  SelectItem,
  TextareaFormField,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { PlusIcon } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { useNavigate } from 'react-router'
import { toast } from 'sonner'
import { z } from 'zod'

import { ValuesTagInput } from '@/components/form'
import { Slot } from '@/edition'
import { type Attribution, attributionInit } from '@/features/productCatalog/metrics/AttributionPreview'
import { AttributionSection, sameAttribution } from '@/features/productCatalog/metrics/AttributionSection'
import {
  MeasureSection,
  measureOf,
  moneyConversion,
} from '@/features/productCatalog/metrics/MeasureSection'
import { MetricBuilderShell } from '@/features/productCatalog/metrics/MetricBuilderShell'
import { MetricFiltersSection } from '@/features/productCatalog/metrics/MetricFiltersSection'
import { MetricPreview } from '@/features/productCatalog/metrics/MetricPreview'
import { aggregationTypeMapper } from '@/features/productCatalog/metrics/ProductMetricsTable'
import { UnitLabelSection } from '@/features/productCatalog/metrics/UnitLabelSection'
import {
  SettingsFieldGrid,
  SettingsSection,
} from '@/features/settings/components/SettingsSection'
import { useZodForm } from '@/hooks/useZodForm'
import { useQuery } from '@/lib/connectrpc'
import {
  measureFields,
  metricFilterSchema,
  refineUnitLabel,
  unitLabelFields,
} from '@/lib/schemas/billableMetrics'
import {
  getBillableMetric,
  listBillableMetrics,
  updateBillableMetric,
} from '@/rpc/api/billablemetrics/v1/billablemetrics-BillableMetricsService_connectquery'
import {
  Aggregation_AggregationType,
  Aggregation_UnitConversion_UnitConversionRounding,
  MetricFilterListSchema,
  MetricFilter_Operator,
  SegmentationMatrixValuesUpdateSchema,
  SegmentationMatrixValuesUpdate_DoubleDimensionValuesSchema,
  SegmentationMatrixValuesUpdate_LinkedDimensionValuesSchema,
  SegmentationMatrixValuesUpdate_LinkedDimensionValues_DimensionValuesSchema,
  SegmentationMatrixValuesUpdate_SingleDimensionValuesSchema,
} from '@/rpc/api/billablemetrics/v1/models_pb';
import { useConfirmationModal } from 'providers/ConfirmationProvider'

import type {
  SegmentationMatrixValuesUpdate,
  SegmentationMatrixValuesUpdate_LinkedDimensionValues_DimensionValues,
} from '@/rpc/api/billablemetrics/v1/models_pb';


interface ProductMetricsEditViewProps {
  metricId: string
}

// Schema for editable fields only
const editMetricSchema = z
  .object({
    name: z.string().min(3, 'Name must be at least 3 characters'),
    description: z.string().optional(),
    unitConversionFactor: z.coerce.number().positive().optional(),
    unitConversionRounding: z.enum(['NONE', 'UP', 'DOWN', 'NEAREST']).optional(),
    // For segmentation, we only allow editing VALUES, not keys or structure
    singleDimensionValues: z.array(z.string()).optional(),
    doubleDimension1Values: z.array(z.string()).optional(),
    doubleDimension2Values: z.array(z.string()).optional(),
    linkedDimensionValues: z
      .array(
        z.object({
          key: z.string().min(1, 'Key cannot be empty'),
          values: z.array(z.string()),
        })
      )
      .optional()
      .refine(
        val => {
          if (!val) return true
          const keys = val.map(v => v.key.trim())
          // No duplicate keys
          return new Set(keys).size === keys.length
        },
        { message: 'All dimension keys must be unique' }
      ),
    filters: z.array(metricFilterSchema).optional(),
    usageBreakdownKey: z.string().optional(),
    ...unitLabelFields,
    ...measureFields,
  })
  .superRefine(refineUnitLabel)

type EditMetricFormData = z.infer<typeof editMetricSchema>

function LabeledValuesTagInput({
  label,
  value,
  onChange,
}: {
  label: string
  value?: string[]
  onChange: (value: string[]) => void
}) {
  return (
    <div className="space-y-2">
      <Label>{label}</Label>
      <ValuesTagInput value={value} onChange={onChange} placeholder="Type and press Enter" />
    </div>
  )
}

function LinkedDimensionsEditor({
  value = [],
  onChange,
  primaryKey,
  linkedKey,
}: {
  value?: Array<{ key: string; values: string[] }>
  onChange: (value: Array<{ key: string; values: string[] }>) => void
  primaryKey?: string
  linkedKey?: string
}) {
  const [entries, setEntries] = useState<Array<{ id: string; key: string; values: string[] }>>(
    () =>
      value.map(({ key, values }) => ({
        id: Math.random().toString(36).substring(2),
        key,
        values,
      }))
  )

  const isOurChangeRef = useRef(false)

  useEffect(() => {
    if (isOurChangeRef.current) {
      isOurChangeRef.current = false
      return
    }

    setEntries(
      value.map(({ key, values }) => ({
        id: Math.random().toString(36).substring(2),
        key,
        values,
      }))
    )

  }, [value])

  const notifyChange = (newEntries: Array<{ id: string; key: string; values: string[] }>) => {
    isOurChangeRef.current = true
    onChange(newEntries.map(({ key, values }) => ({ key: key.trim(), values })))
  }

  const handleAddKey = () => {
    const newEntries = [
      ...entries,
      { id: Math.random().toString(36).substring(2), key: '', values: [] },
    ]
    setEntries(newEntries)
    notifyChange(newEntries)
  }

  const handleRemoveKey = (id: string) => {
    const newEntries = entries.filter(e => e.id !== id)
    setEntries(newEntries)
    notifyChange(newEntries)
  }

  const handleKeyChange = (id: string, newKey: string) => {
    const newEntries = entries.map(e => (e.id === id ? { ...e, key: newKey } : e))
    setEntries(newEntries)
    notifyChange(newEntries)
  }

  const handleValuesChange = (id: string, values: string[]) => {
    const newEntries = entries.map(e => (e.id === id ? { ...e, values } : e))
    setEntries(newEntries)
    notifyChange(newEntries)
  }

  const hasEmptyKeys = entries.some(e => !e.key.trim())
  const hasDuplicates = entries.some(
    (e, i) => e.key.trim() && entries.findIndex(e2 => e2.key.trim() === e.key.trim()) !== i
  )

  return (
    <div className="space-y-4">
      {entries.length === 0 && (
        <div className="text-sm text-muted-foreground p-4 border border-dashed rounded-lg text-center">
          No mappings defined. Add one below.
        </div>
      )}

      {entries.length > 0 && (
        <div className="flex gap-2 items-center text-xs text-muted-foreground">
          <Label className="flex-1">{primaryKey || 'Primary'}</Label>
          <Label className="flex-[2]">{linkedKey || 'Linked'}</Label>
          <div className="w-[72px]" />
        </div>
      )}

      {entries.map(({ id, key, values }, index) => {
        const isDuplicate =
          key.trim() && entries.findIndex(e => e.key.trim() === key.trim()) !== index
        const isEmpty = !key.trim()

        return (
          <div key={id} className="space-y-1">
            <div className="flex gap-2 items-start">
              <div className="flex-1">
                <Input
                  value={key}
                  onChange={e => handleKeyChange(id, e.target.value)}
                  placeholder={`${primaryKey || 'Primary'} (e.g. AWS)`}
                />
                {isEmpty && key !== '' && (
                  <p className="text-xs text-destructive mt-1">Key cannot be empty</p>
                )}
                {isDuplicate && <p className="text-xs text-destructive mt-1">Duplicate key</p>}
              </div>
              <div className="flex-[2]">
                <ValuesTagInput
                  value={values}
                  onChange={vals => handleValuesChange(id, vals)}
                  placeholder={`${linkedKey || 'values'} (e.g. us-east-1, us-west-2)`}
                />
              </div>
              <Button
                type="button"
                variant="outline"
                size="sm"
                onMouseDown={e => {
                  e.preventDefault()
                  handleRemoveKey(id)
                }}
              >
                Remove
              </Button>
            </div>
          </div>
        )
      })}

      <Button
        type="button"
        variant="outline"
        size="sm"
        onMouseDown={e => {
          e.preventDefault()
          handleAddKey()
        }}
        className="w-full mt-2"
      >
        <PlusIcon className="h-4 w-4 mr-2" />
        Add Mapping
      </Button>

      {(hasEmptyKeys || hasDuplicates) && (
        <p className="text-xs text-destructive mt-2">Fix validation errors before saving</p>
      )}
    </div>
  )
}

export const ProductMetricsEditView = ({ metricId }: ProductMetricsEditViewProps) => {
  const queryClient = useQueryClient()
  const [isSubmitting, setIsSubmitting] = useState(false)
  const navigate = useNavigate()
  const showConfirmation = useConfirmationModal()

  const metricQuery = useQuery(getBillableMetric, { id: metricId })
  const metric = metricQuery.data?.billableMetric
  const storedAttribution: Attribution = metric?.attributedTo && {
    typeId: metric.attributedTo.resourceTypeId,
    property: metric.attributedTo.property,
  }
  const [attribution, setAttribution] = useState<Attribution | null>(null)
  const currentAttribution = attribution === null ? storedAttribution : attribution
  const attributionChanged = attribution !== null && !sameAttribution(attribution, storedAttribution)
  const [previewed, setPreviewed] = useState(true)

  // Track segmentation matrix type (immutable, just for display)
  const [matrixType, setMatrixType] = useState<'NONE' | 'SINGLE' | 'DOUBLE' | 'LINKED'>('NONE')
  const [dimensionKeys, setDimensionKeys] = useState<{
    single?: string
    double1?: string
    double2?: string
    linkedKey?: string
    linkedLinkedKey?: string
  }>({})

  const updateBillableMetricMut = useMutation(updateBillableMetric, {
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: createConnectQueryKey({
        schema: listBillableMetrics.parent,
        cardinality: undefined
      }) })
      await queryClient.invalidateQueries({ queryKey: createConnectQueryKey({
        schema: getBillableMetric.parent,
        cardinality: undefined
      }) })
      toast.success('Metric updated successfully')
    },
    onError: error => {
      toast.error(
        error.code === Code.FailedPrecondition
          ? error.rawMessage
          : 'Failed to update metric: ' + error.message
      )
    },
  })

  const methods = useZodForm({
    schema: editMetricSchema,
    defaultValues: {
      name: '',
      description: '',
      unitConversionRounding: 'NONE',
      unitSingular: '',
      unitPlural: '',
      measures: 'QUANTITY',
      amountsIn: 'WHOLE',
    },
  })

  // Feed the LIVE unit-conversion factor into the preview: the aggregation type/key are
  // immutable (from the saved metric), but the factor is editable, so the preview must
  // read the form value rather than the persisted aggregation to reflect edits.
  const watchedFactor = methods.watch('unitConversionFactor')
  const [measures, amountsIn] = methods.watch(['measures', 'amountsIn'])
  const measured =
    !!metric?.aggregation &&
    metric.aggregation.aggregationType !== Aggregation_AggregationType.COUNT &&
    metric.aggregation.aggregationType !== Aggregation_AggregationType.COUNT_DISTINCT
  const money = measured && measures === 'MONEY'
  const shownFactor = money ? moneyConversion(amountsIn).factor : watchedFactor
  // Live filters drive the preview so edits show immediately (op string → proto enum).
  const watchedFilters = methods.watch('filters')
  const previewFilters = (watchedFilters ?? []).map(f => ({
    property: f.property,
    op: MetricFilter_Operator[f.op],
    values: f.values,
  }))
  const previewAggregation = metric?.aggregation
    ? {
        aggregationType: metric.aggregation.aggregationType,
        aggregationKey: metric.aggregation.aggregationKey,
        unitConversion:
          shownFactor != null
            ? {
                factor: shownFactor,
                rounding: Aggregation_UnitConversion_UnitConversionRounding.NONE,
              }
            : undefined,
      }
    : undefined

  // Load metric data
  useEffect(() => {
    if (metric) {
      const matrix = metric.segmentationMatrix?.matrix
      const aggregationType = metric.aggregation?.aggregationType

      // Prepare dimension values
      let singleValues: string[] | undefined
      let double1Values: string[] | undefined
      let double2Values: string[] | undefined
      let linkedValues: Array<{ key: string; values: string[] }> | undefined

      // Determine matrix type and extract keys/values
      if (matrix?.case === 'single' && matrix.value.dimension) {
        setMatrixType('SINGLE')
        setDimensionKeys({ single: matrix.value.dimension.key })
        singleValues = matrix.value.dimension.values || []
      } else if (matrix?.case === 'double') {
        setMatrixType('DOUBLE')
        setDimensionKeys({
          double1: matrix.value.dimension1?.key,
          double2: matrix.value.dimension2?.key,
        })
        double1Values = matrix.value.dimension1?.values || []
        double2Values = matrix.value.dimension2?.values || []
      } else if (matrix?.case === 'linked') {
        setMatrixType('LINKED')
        setDimensionKeys({
          linkedKey: matrix.value.dimensionKey,
          linkedLinkedKey: matrix.value.linkedDimensionKey,
        })

        linkedValues = Object.entries(matrix.value.values || {}).map(([key, val]) => ({
          key,
          values: val.values || [],
        }))
      } else {
        setMatrixType('NONE')
      }

      // Unit conversion should be hidden/reset for COUNT and COUNT_DISTINCT
      const showUnitConversion =
        aggregationType !== Aggregation_AggregationType.COUNT &&
        aggregationType !== Aggregation_AggregationType.COUNT_DISTINCT

      const roundingKey =
        showUnitConversion && metric.aggregation?.unitConversion?.rounding !== undefined
          ? (Object.keys(Aggregation_UnitConversion_UnitConversionRounding).find(
              key =>
                Aggregation_UnitConversion_UnitConversionRounding[
                  key as keyof typeof Aggregation_UnitConversion_UnitConversionRounding
                ] === metric.aggregation?.unitConversion?.rounding
            ) as keyof typeof Aggregation_UnitConversion_UnitConversionRounding | undefined)
          : undefined

      // Reset with ALL values including dimension values
      methods.reset({
        name: metric.name,
        description: metric.description || '',
        unitConversionFactor: showUnitConversion
          ? metric.aggregation?.unitConversion?.factor
          : undefined,
        unitConversionRounding: showUnitConversion ? roundingKey || 'NONE' : 'NONE',
        singleDimensionValues: singleValues,
        doubleDimension1Values: double1Values,
        doubleDimension2Values: double2Values,
        linkedDimensionValues: linkedValues,
        filters: metric.filters.map(f => ({
          property: f.property,
          op: MetricFilter_Operator[f.op] as 'EQUAL' | 'NOT_EQUAL' | 'IN' | 'NOT_IN',
          values: f.values,
        })),
        unitSingular: metric.unitLabel?.singular ?? '',
        unitPlural: metric.unitLabel?.plural ?? '',
        usageBreakdownKey: metric.usageBreakdownKey ?? '',
        ...measureOf({
          countsMoney: metric.countsMoney,
          factor: metric.aggregation?.unitConversion?.factor,
        }),
      })
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [metric])

  const safeClosePanel = () => {
    const isDirty = methods.formState.isDirty
    if (isDirty) {
      showConfirmation(
        () => {
          methods.reset()
          navigate('..')
        },
        {
          message:
            'There are unsaved changes. Are you sure you want to close? Your changes will be lost.',
        }
      )
    } else {
      methods.reset()
      navigate('..')
    }
  }

  const handleSubmit = async (data: EditMetricFormData) => {
    setIsSubmitting(true)
    try {
      const filterEmpty = (arr?: string[]) => (arr || []).filter(s => s.trim() !== '')

      let segmentationMatrixValues: SegmentationMatrixValuesUpdate | undefined = undefined

      if (matrixType === 'SINGLE') {
        segmentationMatrixValues = create(SegmentationMatrixValuesUpdateSchema, {
          values: {
            case: 'single',
            value: create(SegmentationMatrixValuesUpdate_SingleDimensionValuesSchema, {
              values: filterEmpty(data.singleDimensionValues),
            }),
          },
        })
      } else if (matrixType === 'DOUBLE') {
        segmentationMatrixValues = create(SegmentationMatrixValuesUpdateSchema, {
          values: {
            case: 'double',
            value: create(SegmentationMatrixValuesUpdate_DoubleDimensionValuesSchema, {
              dimension1Values: filterEmpty(data.doubleDimension1Values),
              dimension2Values: filterEmpty(data.doubleDimension2Values),
            }),
          },
        })
      } else if (matrixType === 'LINKED') {
        const linkedValues: {
          [key: string]: SegmentationMatrixValuesUpdate_LinkedDimensionValues_DimensionValues
        } = {}
        ;(data.linkedDimensionValues || []).forEach(({ key, values }) => {
          if (key.trim()) {
            linkedValues[key.trim()] =
              create(
                SegmentationMatrixValuesUpdate_LinkedDimensionValues_DimensionValuesSchema,
                {
                  values: filterEmpty(values),
                }
              )
          }
        })

        segmentationMatrixValues = create(SegmentationMatrixValuesUpdateSchema, {
          values: {
            case: 'linked',
            value: create(SegmentationMatrixValuesUpdate_LinkedDimensionValuesSchema, {
              values: linkedValues,
            }),
          },
        })
      }

      // Absent = untouched; present with both blank = remove the label.
      const unitSingular = data.unitSingular ?? ''
      const unitPlural = data.unitPlural ?? ''
      const unitLabelChanged =
        !money &&
        (unitSingular !== (metric?.unitLabel?.singular ?? '') ||
          unitPlural !== (metric?.unitLabel?.plural ?? ''))
      const conversion = money
        ? moneyConversion(data.amountsIn)
        : data.unitConversionFactor
          ? { factor: data.unitConversionFactor, rounding: data.unitConversionRounding || 'NONE' }
          : undefined

      // Absent = untouched; blank = remove the breakdown key.
      const usageBreakdownKey = data.usageBreakdownKey?.trim() ?? ''
      const usageBreakdownKeyChanged = usageBreakdownKey !== (metric?.usageBreakdownKey ?? '')

      await updateBillableMetricMut.mutateAsync({
        id: metricId,
        usageBreakdownKey: usageBreakdownKeyChanged ? usageBreakdownKey : undefined,
        name: data.name,
        description: data.description || undefined,
        unitConversion: conversion && {
          factor: conversion.factor,
          rounding: Aggregation_UnitConversion_UnitConversionRounding[conversion.rounding],
        },
        countsMoney: money !== metric?.countsMoney ? money : undefined,
        segmentationMatrixValues,
        unitLabel: unitLabelChanged ? { singular: unitSingular, plural: unitPlural } : undefined,
        attribution: attributionChanged ? { attributedTo: attributionInit(attribution) } : undefined,
        // Always send the (possibly empty) filter list — present replaces, so live edits persist.
        filters: create(MetricFilterListSchema, {
          filters: (data.filters ?? []).map(f => ({
            property: f.property,
            op: MetricFilter_Operator[f.op],
            values: f.values,
          })),
        }),
      })

      methods.reset()
      navigate('..')
    } catch (error) {
      // Error handled by mutation
    } finally {
      setIsSubmitting(false)
    }
  }

  const isLoading = metricQuery.isLoading

  return (
    <MetricBuilderShell
      title="Edit Metric"
      description="Only some properties can be edited. Aggregation dimensions and event settings are immutable."
      onClose={safeClosePanel}
      onSubmit={methods.handleSubmit(handleSubmit)}
      methods={methods}
      formSlot={
        isLoading ? (
          <div className="flex h-40 items-center justify-center text-sm text-muted-foreground">
            Loading metric…
          </div>
        ) : (
          <>
            {/* Immutable Info Section */}
            <div className="space-y-3 p-4 bg-muted/30 rounded-lg border border-border">
                    <div className="grid grid-cols-3 gap-3 text-sm">
                      <div>
                        <div className="text-muted-foreground text-xs">Event Code</div>
                        <div className="font-mono">{metric?.code}</div>
                      </div>
                      <div>
                        <div className="text-muted-foreground text-xs">Aggregation</div>
                        <div className="font-mono">
                          {metric?.aggregation
                            ? aggregationTypeMapper[metric.aggregation.aggregationType]
                            : null}
                          {metric?.aggregation?.aggregationKey &&
                            ` (${metric.aggregation.aggregationKey})`}
                        </div>
                      </div>
                      {metric?.usageGroupKey && (
                        <div>
                          <div className="text-muted-foreground text-xs">Usage Group Key</div>
                          <div className="font-mono">{metric.usageGroupKey}</div>
                        </div>
                      )}
                    </div>
                  </div>

                  {/* Editable Fields */}
                  <SettingsSection
                    divided={false}
                    title="Details"
                    description="Update the metric name and description."
                  >
                    <SettingsFieldGrid>
                      <InputFormField
                        name="name"
                        label="Metric Name"
                        control={methods.control}
                        placeholder="Compute (CPU-seconds)"
                        containerClassName="sm:col-span-2"
                      />

                      <TextareaFormField
                        name="description"
                        label="Description"
                        control={methods.control}
                        placeholder="Serverless compute usage for ..."
                        containerClassName="sm:col-span-2"
                      />
                    </SettingsFieldGrid>
                  </SettingsSection>

                  {measured && (
                    <MeasureSection aggregationKey={metric?.aggregation?.aggregationKey} live />
                  )}

                  {/* Unit Conversion - hidden for counts and amounts of money */}
                  {measured && !money && (
                      <SettingsSection
                        title="Unit Conversion"
                        description="Optional conversion factor and rounding for the aggregated value. Changing it changes how the usage of periods not yet invoiced is billed."
                      >
                        <SettingsFieldGrid>
                          <InputFormField
                            name="unitConversionFactor"
                            label="Factor"
                            control={methods.control}
                            type="number"
                            placeholder="1000"
                          />
                          <SelectFormField
                            name="unitConversionRounding"
                            label="Rounding"
                            control={methods.control}
                            placeholder="Select rounding mode"
                          >
                            <SelectItem value="NONE">None</SelectItem>
                            <SelectItem value="UP">Up</SelectItem>
                            <SelectItem value="DOWN">Down</SelectItem>
                            <SelectItem value="NEAREST">Nearest</SelectItem>
                          </SelectFormField>
                        </SettingsFieldGrid>
                      </SettingsSection>
                    )}

                  {!money && <UnitLabelSection control={methods.control} />}
                  <AttributionSection
                    value={currentAttribution}
                    onChange={setAttribution}
                    metricId={metricId}
                    changed={attributionChanged}
                    onPreviewed={setPreviewed}
                  />

                  <Slot
                    name="metricForm.usageBreakdownKey"
                    control={methods.control}
                    eventCode={metric?.code ?? ''}
                    mode="edit"
                  />

                  {/* Segmentation Matrix Values */}
                  {matrixType !== 'NONE' && (
                    <SettingsSection
                      title="Segmentation Values"
                      description="Dimension keys are immutable. Only values can be edited."
                      action={
                        <Badge variant="secondary" className="text-xs">
                          {matrixType}
                        </Badge>
                      }
                    >
                      <div className="space-y-4">
                        {matrixType === 'SINGLE' && (
                          <div className="space-y-3">
                            <div className="text-sm">
                              <span className="text-muted-foreground">Dimension: </span>
                              <span className="font-mono">{dimensionKeys.single}</span>
                            </div>
                            <GenericFormField
                              control={methods.control}
                              name="singleDimensionValues"
                              render={({ field }) => (
                                <LabeledValuesTagInput
                                  label="Allowed Values"
                                  value={field.value}
                                  onChange={field.onChange}
                                />
                              )}
                            />
                          </div>
                        )}

                        {matrixType === 'DOUBLE' && (
                          <div className="space-y-4">
                            <div className="space-y-3">
                              <div className="text-sm">
                                <span className="text-muted-foreground">Dimension 1: </span>
                                <span className="font-mono">{dimensionKeys.double1}</span>
                              </div>
                              <GenericFormField
                                control={methods.control}
                                name="doubleDimension1Values"
                                render={({ field }) => (
                                  <LabeledValuesTagInput
                                    label="Allowed Values"
                                    value={field.value}
                                    onChange={field.onChange}
                                  />
                                )}
                              />
                            </div>
                            <div className="space-y-3">
                              <div className="text-sm">
                                <span className="text-muted-foreground">Dimension 2: </span>
                                <span className="font-mono">{dimensionKeys.double2}</span>
                              </div>
                              <GenericFormField
                                control={methods.control}
                                name="doubleDimension2Values"
                                render={({ field }) => (
                                  <LabeledValuesTagInput
                                    label="Allowed Values"
                                    value={field.value}
                                    onChange={field.onChange}
                                  />
                                )}
                              />
                            </div>
                          </div>
                        )}

                        {matrixType === 'LINKED' && (
                          <div className="space-y-3">
                            <div className="text-sm space-y-1">
                              <div>
                                <span className="text-muted-foreground">Primary: </span>
                                <span className="font-mono">{dimensionKeys.linkedKey}</span>
                              </div>
                              <div>
                                <span className="text-muted-foreground">Linked: </span>
                                <span className="font-mono">{dimensionKeys.linkedLinkedKey}</span>
                              </div>
                            </div>
                            <GenericFormField
                              control={methods.control}
                              name="linkedDimensionValues"
                              render={({ field }) => (
                                <LinkedDimensionsEditor
                                  value={field.value}
                                  onChange={val => {
                                    field.onChange(val)
                                    methods.trigger('linkedDimensionValues')
                                  }}
                                  primaryKey={dimensionKeys.linkedKey}
                                  linkedKey={dimensionKeys.linkedLinkedKey}
                                />
                              )}
                            />
                          </div>
                        )}
                      </div>
                    </SettingsSection>
                  )}

            <MetricFiltersSection control={methods.control} eventCode={metric?.code} />
          </>
        )
      }
      previewSlot={
        metric ? (
          <MetricPreview
            code={metric.code}
            aggregation={previewAggregation}
            segmentationMatrix={metric.segmentationMatrix}
            filters={previewFilters}
            usageGroupKey={metric.usageGroupKey}
          />
        ) : null
      }
      footerSlot={
        <>
          <Button
            type="button"
            variant="outline"
            onClick={safeClosePanel}
            disabled={isSubmitting}
          >
            Cancel
          </Button>
          <Button type="submit" disabled={!methods.formState.isValid || !previewed || isSubmitting}>
            {isSubmitting ? 'Saving...' : 'Save Changes'}
          </Button>
        </>
      }
    />
  )
}
