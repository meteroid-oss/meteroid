import { skipToken } from '@connectrpc/connect-query'
import {
  Badge,
  Button,
  Separator,
  SidePanel,
  SidePanelBody,
  SidePanelCancel,
  SidePanelDestructive,
  SidePanelFooter,
  SidePanelHeader,
  Skeleton,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
} from '@md/ui'
import { useState } from 'react'
import { Link, useNavigate, useParams } from 'react-router'

import { LocalId } from '@/components/LocalId'
import { PanelEmptyState } from '@/components/empty-state/PanelEmptyState'
import { CustomPropertyValue } from '@/features/customproperties/CustomPropertyValue'
import { useCustomPropertyRows } from '@/features/customproperties/useCustomPropertyRows'
import { ExplainDialog } from '@/features/entitlements/explain/ExplainDialog'
import { FeatureLimitQuantity } from '@/features/entitlements/features/FeatureLimitQuantity'
import { FeatureStatusBadge } from '@/features/entitlements/features/FeatureStatusBadge'
import { FeatureUsedBy } from '@/features/entitlements/features/FeatureUsedBy'
import {
  capitalize,
  KIND_ICON,
  KIND_NAME,
  kindKey,
} from '@/features/entitlements/features/featureKind'
import {
  FeatureActionDialog,
  PendingFeatureAction,
} from '@/features/entitlements/features/statusActions'
import {
  appliesPerLabel,
  countingOf,
  isAppCounted,
  isCreditCounted,
  kindLabel,
  policyLabel,
} from '@/features/entitlements/model'
import { EntitlementRowsEditor } from '@/features/entitlements/rows/EntitlementRowsEditor'
import { useCreditUnit } from '@/features/entitlements/useCreditUnit'
import { useResourceTypes } from '@/features/resources/hooks'
import { useBasePath } from '@/hooks/useBasePath'
import { usePermissions } from '@/hooks/usePermissions'
import { useQuery } from '@/lib/connectrpc'
import { env } from '@/lib/env'
import { getBillableMetric } from '@/rpc/api/billablemetrics/v1/billablemetrics-BillableMetricsService_connectquery'
import { CustomPropertyEntityType } from '@/rpc/api/customproperties/v1/models_pb'
import { getFeature } from '@/rpc/api/entitlements/v1/entitlements-EntitlementsService_connectquery'
import {
  type Feature,
  FeatureKind,
  FeatureStatus,
  FeatureValueType,
} from '@/rpc/api/entitlements/v1/models_pb'
import { parseAndFormatDate } from '@/utils/date'

const DetailRow = ({ label, children }: { label: React.ReactNode; children: React.ReactNode }) => (
  <div className="flex items-start gap-2">
    <span className="w-36 shrink-0 text-sm text-muted-foreground">{label}</span>
    <div className="min-w-0 text-sm">{children}</div>
  </div>
)

const MetricLink = ({ metricId }: { metricId: string }) => {
  const basePath = useBasePath()
  const name = useQuery(getBillableMetric, { id: metricId }).data?.billableMetric?.name
  return (
    <Link to={`${basePath}/metrics/${metricId}`} className="font-medium text-brand hover:underline">
      {name ?? metricId}
    </Link>
  )
}

const FeatureDetails = ({ feature, readOnly }: { feature: Feature; readOnly: boolean }) => {
  const { byId: typesById, hasTypes } = useResourceTypes()
  const customPropertyRows = useCustomPropertyRows(
    CustomPropertyEntityType.FEATURE,
    feature.customProperties
  )
  const kind = kindKey(feature.kind)
  const KindIcon = KIND_ICON[kind]
  const isLimit = feature.kind === FeatureKind.LIMIT
  const isValue = feature.kind === FeatureKind.VALUE
  const credits = isCreditCounted(feature)
  const creditUnit = useCreditUnit(feature)
  const options =
    isValue && feature.value?.type === FeatureValueType.SELECT ? feature.value.options : []

  return (
    <div className="flex flex-col gap-3">
      <DetailRow label="ID">
        <LocalId localId={feature.id} className="max-w-48" />
      </DetailRow>
      <DetailRow label="Kind">
        <span className="inline-flex items-center gap-1.5">
          <KindIcon size={14} className="text-muted-foreground" />
          {KIND_NAME[kind]}
        </span>
      </DetailRow>
      {isValue && <DetailRow label="Value type">{kindLabel(feature)}</DetailRow>}
      {options.length > 0 && (
        <DetailRow label={feature.value?.ordered ? 'Options (lowest first)' : 'Options'}>
          <div className="flex flex-wrap gap-1.5">
            {options.map(o => (
              <Badge key={o} variant="secondary" size="sm">
                {o}
              </Badge>
            ))}
          </div>
        </DetailRow>
      )}
      {((isLimit && !credits) || isValue) && (
        <DetailRow label="Unit">{feature.unit || '—'}</DetailRow>
      )}
      {isLimit && (
        <DetailRow label="Counted by">
          {feature.limit?.metricId ? (
            <MetricLink metricId={feature.limit.metricId} />
          ) : isAppCounted(feature) ? (
            'Your app'
          ) : credits ? (
            `Credits${creditUnit ? ` · ${creditUnit.pluralName}` : ''}`
          ) : (
            '—'
          )}
        </DetailRow>
      )}
      {hasTypes && <DetailRow label="Applies per">{appliesPerLabel(feature, typesById)}</DetailRow>}
      {isLimit && (
        <DetailRow label="Policy">
          {capitalize(policyLabel(feature.policy, countingOf(feature)))}
        </DetailRow>
      )}
      {isLimit && !credits && env.entitlementsEnabled && (
        <FeatureLimitQuantity featureId={feature.id} readOnly={readOnly} Row={DetailRow} />
      )}
      <DetailRow label="Product">{feature.product?.name ?? '—'}</DetailRow>
      {feature.group && <DetailRow label="Group">{feature.group}</DetailRow>}
      <DetailRow label="Created">{parseAndFormatDate(feature.createdAt)}</DetailRow>
      <DetailRow label="Description">
        <span className="whitespace-pre-wrap">{feature.description || '—'}</span>
      </DetailRow>
      {customPropertyRows.length > 0 && (
        <>
          <Separator className="h-[0.5px]" />
          <div className="text-sm font-semibold">Custom properties</div>
          {customPropertyRows.map(row => (
            <DetailRow key={row.key} label={row.label}>
              <CustomPropertyValue def={row.def} value={row.raw} />
            </DetailRow>
          ))}
        </>
      )}
    </div>
  )
}

export const FeatureDetailSheet = () => {
  const { featureId } = useParams<{ featureId: string }>()
  const navigate = useNavigate()
  const { has } = usePermissions()
  const [pendingAction, setPendingAction] = useState<PendingFeatureAction | null>(null)
  const [tab, setTab] = useState('details')
  const [evaluating, setEvaluating] = useState(false)

  const featureQuery = useQuery(getFeature, featureId ? { id: featureId } : skipToken)
  const feature = featureQuery.data?.feature
  const isArchived = feature?.status === FeatureStatus.ARCHIVED

  // A dialog opened from the panel renders outside it: a click in it mustn't close the panel.
  const onOpenChange = (open: boolean) => {
    if (!open && !pendingAction && !evaluating) navigate('..')
  }
  const canManage = has('catalog:manage')

  return (
    <>
      {/* As wide as its edit form: Edit doesn't change the width. */}
      <SidePanel open onOpenChange={onOpenChange} size="md">
        <SidePanelHeader
          title={feature?.name ?? 'Feature'}
          tag={feature && <FeatureStatusBadge status={feature.status} />}
          actions={
            feature && (
              <>
                {env.entitlementsEnabled && !isArchived && (
                  <Button size="sm" variant="ghost" onClick={() => setEvaluating(true)}>
                    Evaluate…
                  </Button>
                )}
                {canManage && !isArchived && (
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() =>
                      setPendingAction({
                        feature,
                        target:
                          feature.status === FeatureStatus.ACTIVE
                            ? FeatureStatus.DISABLED
                            : FeatureStatus.ACTIVE,
                      })
                    }
                  >
                    {feature.status === FeatureStatus.ACTIVE ? 'Disable' : 'Enable'}
                  </Button>
                )}
              </>
            )
          }
        />

        <SidePanelBody className="pt-4">
          {featureQuery.isLoading && (
            <div className="flex flex-col gap-3 py-4">
              <Skeleton className="h-4 w-64" />
              <Skeleton className="h-4 w-56" />
              <Skeleton className="h-4 w-48" />
              <Skeleton className="h-4 w-60" />
            </div>
          )}

          {!featureQuery.isLoading && !feature && <PanelEmptyState title="Feature not found" />}

          {feature && (
            <>
              <div className="mb-3 flex">
                <LocalId localId={feature.code} className="font-mono" />
              </div>
              <Tabs value={tab} onValueChange={setTab} className="flex flex-col gap-4">
                {env.entitlementsEnabled && (
                  <TabsList variant="underline" className="w-full">
                    <TabsTrigger value="details">Details</TabsTrigger>
                    <TabsTrigger value="usedBy">Used by</TabsTrigger>
                    <TabsTrigger value="defaults">Defaults</TabsTrigger>
                  </TabsList>
                )}
                <TabsContent value="details" className="mt-0">
                  <FeatureDetails feature={feature} readOnly={isArchived} />
                </TabsContent>
                {env.entitlementsEnabled && (
                  <>
                    <TabsContent value="usedBy" className="mt-0">
                      <FeatureUsedBy feature={feature} />
                    </TabsContent>
                    <TabsContent value="defaults" className="mt-0">
                      <EntitlementRowsEditor
                        owner={{ case: 'featureId', value: feature.id }}
                        feature={feature}
                        canEdit={!isArchived && canManage}
                        title="Defaults"
                        emptyText="No default"
                        reaches={
                          feature.product
                            ? [
                                {
                                  owner: { case: 'featureEveryoneId', value: feature.id },
                                  label: 'Everyone',
                                },
                                {
                                  owner: { case: 'featureId', value: feature.id },
                                  label: 'Holders of this product',
                                },
                              ]
                            : [
                                {
                                  owner: { case: 'featureId', value: feature.id },
                                  label: 'Everyone',
                                },
                                {
                                  owner: { case: 'featureEveryoneId', value: feature.id },
                                  label: 'Everyone',
                                  addable: false,
                                },
                              ]
                        }
                      />
                    </TabsContent>
                  </>
                )}
              </Tabs>
            </>
          )}
        </SidePanelBody>

        <SidePanelFooter
          start={
            feature &&
            canManage &&
            !isArchived && (
              <SidePanelDestructive
                onClick={() => setPendingAction({ feature, target: FeatureStatus.ARCHIVED })}
              >
                Archive feature
              </SidePanelDestructive>
            )
          }
        >
          <SidePanelCancel>Close</SidePanelCancel>
          {feature && canManage && (
            <>
              {isArchived ? (
                <Button
                  variant="primary"
                  size="sm"
                  data-panel-primary
                  onClick={() => setPendingAction({ feature, target: FeatureStatus.ACTIVE })}
                >
                  Restore feature
                </Button>
              ) : (
                <Button
                  variant="primary"
                  size="sm"
                  data-panel-primary
                  onClick={() => navigate(`../edit/${feature.id}`)}
                >
                  Edit feature
                </Button>
              )}
            </>
          )}
        </SidePanelFooter>
      </SidePanel>

      {evaluating && feature && (
        <ExplainDialog feature={feature} onClose={() => setEvaluating(false)} />
      )}

      <FeatureActionDialog
        pending={pendingAction}
        onClose={() => setPendingAction(null)}
        onDone={() => navigate('..')}
      />
    </>
  )
}
