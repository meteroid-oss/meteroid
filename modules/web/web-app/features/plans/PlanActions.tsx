import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import {
  Button,
  Checkbox,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  Modal,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { useAtom } from 'jotai'
import {
  ArchiveIcon,
  ArchiveRestoreIcon,
  ChevronDown,
  CoinsIcon,
  HistoryIcon,
  PencilIcon,
  Settings2,
  Waypoints,
} from 'lucide-react'
import { useEffect, useState } from 'react'
import { Link, useNavigate } from 'react-router'
import { toast } from 'sonner'

import ConfirmationModal from '@/components/ConfirmationModal'
import { slotItems } from '@/edition'
import { MakePlanPaidDialog } from '@/features/plans/MakePlanPaidDialog'
import {
  useIsDraftVersion,
  usePlanOverview,
  usePlanWithVersion,
} from '@/features/plans/hooks/usePlan'
import { editedComponentsAtom } from '@/features/plans/pricecomponents/utils'
import { useBasePath } from '@/hooks/useBasePath'
import { useIsExpressOrganization } from '@/hooks/useIsExpressOrganization'
import { usePermissions } from '@/hooks/usePermissions'
import { listAddOns } from '@/rpc/api/addons/v1/addons-AddOnsService_connectquery'
import { PlanStatus, PlanType } from '@/rpc/api/plans/v1/models_pb'
import {
  archivePlan,
  copyVersionToDraft,
  discardDraftVersion,
  getPlanOverview,
  getPlanWithVersion,
  listPlanVersionById,
  listPlans,
  publishPlanVersion,
  unarchivePlan,
} from '@/rpc/api/plans/v1/plans-PlansService_connectquery'

import type { PlanRolloutLinks, PlanRolloutsContext } from '@/edition/types'

const useNoPlanRollouts = (_ctx: PlanRolloutsContext): PlanRolloutLinks | undefined => undefined

/** The plan's rollout links, from the edition: unset without rollouts or the right to plan one. */
export const usePlanRolloutLinks = () => {
  const overview = usePlanOverview()
  const usePlanRollouts = slotItems('planDetail.rollouts')[0]?.useLinks ?? useNoPlanRollouts
  return usePlanRollouts({
    planId: overview?.id,
    activeVersionId: overview?.activeVersion?.id,
    activeVersion: overview?.activeVersion?.version,
  })
}

/** A published version is edited through the draft: open it, or copy this version into a new one. */
export const useEditInDraft = () => {
  const overview = usePlanOverview()
  const { plan, version } = usePlanWithVersion()
  const navigate = useNavigate()
  const basePath = useBasePath()
  const queryClient = useQueryClient()

  const copyToDraftMutation = useMutation(copyVersionToDraft, {
    onSuccess: async () => {
      await queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: listPlans.parent,
          cardinality: undefined,
        }),
      })
    },
  })

  const hasDraft = !!overview?.hasDraftVersion

  const open = async () => {
    if (overview?.hasDraftVersion) {
      navigate(`${basePath}/plans/${overview.localId}/draft`)
      return
    }
    if (!overview || !plan || !version) return
    await copyToDraftMutation.mutateAsync({ planId: plan.id, planVersionId: version.id })
    navigate(`${basePath}/plans/${plan.id}/draft`)
  }

  return { hasDraft, open, pending: copyToDraftMutation.isPending }
}

/** The header's actions: a draft is discarded or published, a published version drafted from. */
export const PlanActions = ({ onHistory }: { onHistory?: () => void }) => {
  const isExpress = useIsExpressOrganization()
  const canManage = usePermissions().has('catalog:manage')
  const [editedComponents] = useAtom(editedComponentsAtom)
  const [isBusy, setIsBusy] = useState(false)
  const [isConfirmOpen, setConfirmOpen] = useState(false)
  const [isPublishOpen, setPublishOpen] = useState(false)
  const [migrateAfter, setMigrateAfter] = useState(true)
  const [makingPaid, setMakingPaid] = useState(false)
  const queryClient = useQueryClient()

  const wip = editedComponents.length > 0

  const overview = usePlanOverview()

  const isDraft = useIsDraftVersion()

  const planWithVersion = usePlanWithVersion()

  const navigate = useNavigate()
  const basePath = useBasePath()

  const [, setEditedComponents] = useAtom(editedComponentsAtom)

  const resetAtoms = () => {
    setEditedComponents([])
  }

  useEffect(() => {
    setIsBusy(false)
    return () => setIsBusy(false)
  }, [isDraft])

  const discardDraftMutation = useMutation(discardDraftVersion, {
    onSuccess: async () => {
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: listPlans.parent,
          cardinality: undefined,
        }),
      })
    },
  })

  const confirmDiscardDraft = () => {
    setConfirmOpen(true)
  }

  const discardDraft = async () => {
    if (!overview || !planWithVersion.plan || !planWithVersion.version) return
    setIsBusy(true)

    await discardDraftMutation.mutateAsync({
      planId: planWithVersion.plan.id,
      planVersionId: planWithVersion.version.id,
    })
    resetAtoms()

    if (overview?.activeVersion) {
      navigate(`${basePath}/plans/${planWithVersion.plan.id}`)
    } else {
      navigate(`${basePath}/plans`)
    }
  }

  const rollouts = usePlanRolloutLinks()
  const live = overview?.activeVersion
  const subscriptions = overview?.subscriptionCount ?? 0
  const onLive = live?.subscriptionCount ?? 0
  // Publishing over a version with subscriptions: their migration planned next, unless unticked.
  const migrating = !!rollouts && !!live && subscriptions > 0 && migrateAfter

  const publishPlanMutation = useMutation(publishPlanVersion, {
    onSuccess: async res => {
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: getPlanOverview.parent,
          cardinality: undefined,
        }),
      })
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: getPlanWithVersion.parent,
          cardinality: undefined,
        }),
      })
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: listPlans.parent,
          cardinality: undefined,
        }),
      })
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: listPlanVersionById.parent,
          cardinality: undefined,
        }),
      })
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: listAddOns.parent,
          cardinality: undefined,
        }),
      })

      const version = res.planVersion?.version
      setIsBusy(false)

      if (migrating && rollouts && res.planVersion) {
        navigate(rollouts.migrateTo(res.planVersion.id))
        return
      }
      navigate(`${basePath}/plans/${planWithVersion.plan?.id}/${version}`)
    },
  })

  const publishPlan = async () => {
    setIsBusy(true)

    if (!overview || !planWithVersion.plan || !planWithVersion.version) return

    await publishPlanMutation.mutateAsync({
      planId: planWithVersion.plan.id,
      planVersionId: planWithVersion.version.id,
    })
  }

  const editInDraft = useEditInDraft()

  const archiveMutation = useMutation(archivePlan, {
    onSuccess: async () => {
      await queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: listPlans.parent,
          cardinality: undefined,
        }),
      })
      await queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: getPlanWithVersion.parent,
          cardinality: undefined,
        }),
      })
      await queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: getPlanOverview.parent,
          cardinality: undefined,
        }),
      })
      toast.success('Plan archived successfully')
    },
    onError: () => {
      toast.error('Failed to archive plan')
    },
  })

  const unarchiveMutation = useMutation(unarchivePlan, {
    onSuccess: async () => {
      await queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: listPlans.parent,
          cardinality: undefined,
        }),
      })
      await queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: getPlanWithVersion.parent,
          cardinality: undefined,
        }),
      })
      await queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: getPlanOverview.parent,
          cardinality: undefined,
        }),
      })
      toast.success('Plan unarchived successfully')
    },
    onError: () => {
      toast.error('Failed to unarchive plan')
    },
  })

  const handleArchive = () => {
    if (planWithVersion.plan) {
      archiveMutation.mutate({ id: planWithVersion.plan.id })
    }
  }

  const handleUnarchive = () => {
    if (planWithVersion.plan) {
      unarchiveMutation.mutate({ id: planWithVersion.plan.id })
    }
  }

  const isOutdatedDraft = isDraft && planWithVersion.version?.usesProductPricing === false

  if (isExpress || !canManage) return null

  const number = planWithVersion.version?.version
  const plan = planWithVersion.plan
  const free = plan?.planType === PlanType.FREE
  const makePaidDialog = makingPaid && plan && (
    <MakePlanPaidDialog
      planId={plan.id}
      planLocalId={plan.localId}
      onClose={() => setMakingPaid(false)}
    />
  )

  return isDraft ? (
    <>
      {/* The top bar's buttons, as on the other detail pages: 28px, the primary action last. */}
      {wip && <span className="text-[13px] text-warning">A charge being edited is not saved</span>}
      <div className="flex items-center gap-2">
        {free && !isOutdatedDraft && (
          <Button variant="secondary" size="sm" hasIcon onClick={() => setMakingPaid(true)}>
            <CoinsIcon size={14} className="text-muted-foreground" /> Make it paid
          </Button>
        )}
        {!isOutdatedDraft && (
          <Button variant="secondary" size="sm" hasIcon onClick={() => navigate('edit-overview')}>
            <Settings2 size={14} className="text-muted-foreground" /> Edit details
          </Button>
        )}
        <Button
          variant="secondary"
          size="sm"
          className="text-tag-destructive hover:text-tag-destructive"
          onClick={confirmDiscardDraft}
        >
          Discard draft
        </Button>
        {!isOutdatedDraft && (
          <Button
            variant="primary"
            size="sm"
            disabled={wip || isBusy}
            onClick={() => setPublishOpen(true)}
          >
            Review &amp; publish{number ? ` v${number}` : ''}
          </Button>
        )}
      </div>
      <ConfirmationModal
        visible={isPublishOpen}
        header={
          live
            ? `Publish${number ? ` v${number}` : ' this version'}`
            : `Publish ${planWithVersion.plan?.name ?? 'this plan'}`
        }
        buttonLabel={migrating ? 'Publish and plan the migration' : 'Publish'}
        onSelectCancel={() => setPublishOpen(false)}
        onSelectConfirm={() => {
          setPublishOpen(false)
          void publishPlan().catch(() => setIsBusy(false))
        }}
      >
        <Modal.Content>
          <p className="py-4 text-sm text-muted-foreground">
            {live
              ? `New subscriptions get${number ? ` v${number}` : ' this version'} and its prices.`
              : 'The plan becomes active and customers can subscribe to it. Later changes go into a new version.'}
            {live && onLive > 0
              ? onLive === 1
                ? ` The subscription on v${live.version} stays on it until you migrate it.`
                : ` The ${onLive} subscriptions on v${live.version} stay on it until you migrate them.`
              : ''}
          </p>
          {rollouts && live && subscriptions > 0 && (
            <label className="flex items-start gap-2 pb-4 text-sm">
              <Checkbox
                className="mt-0.5"
                checked={migrateAfter}
                onCheckedChange={checked => setMigrateAfter(checked === true)}
              />
              <span>
                {subscriptions === 1 ? 'Then plan its migration' : 'Then plan their migration'}
                <span className="block text-xs text-muted-foreground">
                  {subscriptions === 1
                    ? 'It moves on its renewal and is told ahead; nothing is written before you schedule it.'
                    : 'Each moves on its renewal and is told ahead; nothing is written before you schedule it.'}
                </span>
              </span>
            </label>
          )}
        </Modal.Content>
      </ConfirmationModal>
      <ConfirmationModal
        visible={isConfirmOpen}
        danger
        header="Discard this draft"
        buttonLabel="Discard"
        onSelectCancel={() => setConfirmOpen(false)}
        onSelectConfirm={() => {
          discardDraft()
          setConfirmOpen(false)
        }}
      >
        <Modal.Content>
          <p className="py-4 text-sm text-muted-foreground">
            Its changes are lost. The published version stays as it is.
          </p>
        </Modal.Content>
      </ConfirmationModal>
      {makePaidDialog}
    </>
  ) : (
    <div className="flex items-center gap-2">
      {onHistory && (
        <Button variant="secondary" size="sm" hasIcon onClick={onHistory}>
          <HistoryIcon size={14} className="text-muted-foreground" /> Version history
        </Button>
      )}
      {rollouts?.migrate && (
        <Button asChild variant="secondary" size="sm" hasIcon>
          <Link to={rollouts.migrate.href}>
            <Waypoints size={14} className="text-muted-foreground" /> Migrate subscriptions
            {rollouts.migrate.subscriptions !== undefined && (
              <span className="text-muted-foreground">{rollouts.migrate.subscriptions}</span>
            )}
          </Link>
        </Button>
      )}
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button variant="secondary" className="gap-1.5 pr-2" size="sm">
            Actions <ChevronDown className="h-3.5 w-3.5 text-muted-foreground" />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end">
          <DropdownMenuItem onClick={() => navigate('edit-overview')}>
            <Settings2 size={16} className="mr-2" />
            Edit plan details
          </DropdownMenuItem>
          {planWithVersion.plan?.planStatus === PlanStatus.ARCHIVED ? (
            <DropdownMenuItem onClick={handleUnarchive}>
              <ArchiveRestoreIcon size={16} className="mr-2" />
              Unarchive
            </DropdownMenuItem>
          ) : (
            <>
              {free && (
                <DropdownMenuItem onClick={() => setMakingPaid(true)}>
                  <CoinsIcon size={16} className="mr-2" />
                  Make it paid
                </DropdownMenuItem>
              )}
              {rollouts && (
                <DropdownMenuItem onClick={() => navigate(rollouts.retire)}>
                  <Waypoints size={16} className="mr-2" />
                  <span className="flex flex-col">
                    Retire plan…
                    <span className="text-xs text-muted-foreground">
                      Move its subscriptions to another plan, then archive it
                    </span>
                  </span>
                </DropdownMenuItem>
              )}
              <DropdownMenuItem onClick={handleArchive}>
                <ArchiveIcon size={16} className="mr-2" />
                <span className="flex flex-col">
                  Archive
                  {rollouts && (
                    <span className="text-xs text-muted-foreground">
                      No new subscriptions; current ones keep billing on it
                    </span>
                  )}
                </span>
              </DropdownMenuItem>
            </>
          )}
        </DropdownMenuContent>
      </DropdownMenu>
      <Button
        variant="primary"
        size="sm"
        hasIcon
        disabled={editInDraft.pending}
        onClick={() => void editInDraft.open()}
      >
        <PencilIcon size={14} />
        {editInDraft.hasDraft
          ? 'Continue the draft'
          : free
            ? 'Edit in a draft'
            : 'Edit prices in a draft'}
      </Button>
      {makePaidDialog}
    </div>
  )
}
