import { ConnectError } from '@connectrpc/connect'
import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Skeleton } from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { FunctionComponent } from 'react'
import { toast } from 'sonner'

import {
  SettingsRow,
  SettingsRowGroup,
  SettingsSection,
} from '@/features/settings/components/SettingsSection'
import { usePermissions } from '@/hooks/usePermissions'
import { useQuery } from '@/lib/connectrpc'
import { BillingCycleAlignment } from '@/rpc/api/shared/v1/shared_pb'
import {
  getPlanChangeSettings,
  updatePlanChangeSettings,
} from '@/rpc/api/subscriptions/v1/subscriptions-SubscriptionsService_connectquery'

const ALIGNMENTS = [
  {
    value: BillingCycleAlignment.UNCHANGED,
    label: 'Unchanged',
    hint: 'Partial period to the usual billing day',
  },
  {
    value: BillingCycleAlignment.PLAN_CHANGE_DATE,
    label: 'Plan change date',
    hint: 'Full period from the change',
  },
  {
    value: BillingCycleAlignment.START_OF_MONTH,
    label: 'Start of month',
    hint: 'Partial period to the next 1st',
  },
] as const

export const PlanChangesTab: FunctionComponent = () => {
  const queryClient = useQueryClient()
  const canManage = usePermissions().has('policies:manage')
  const settings = useQuery(getPlanChangeSettings, {}).data?.settings
  const update = useMutation(updatePlanChangeSettings, {
    onSuccess: () => {
      toast.success('Saved')
      return queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({ schema: getPlanChangeSettings, cardinality: undefined }),
      })
    },
    onError: (e: Error) =>
      toast.error(ConnectError.from(e).rawMessage || 'Something went wrong, please try again'),
  })
  const current = ALIGNMENTS.find(a => a.value === settings?.periodChangeAlignment) ?? ALIGNMENTS[0]
  return (
    <div className="flex max-w-3xl flex-col gap-6">
      <SettingsSection
        divided={false}
        title="Billing cycle"
        description="What an immediate plan change does to the customer's billing day. You can pick another option for a single change when you change the plan."
        readOnly={!canManage}
      >
        <SettingsRowGroup>
          <SettingsRow
            title="Moving to another billing period"
            description="For example monthly to annual. A change that keeps the billing period always keeps the billing day."
          >
            {settings ? (
              <Select
                value={String(current.value)}
                disabled={!canManage || update.isPending}
                onValueChange={value =>
                  update.mutate({ periodChangeAlignment: Number(value) as BillingCycleAlignment })
                }
              >
                <SelectTrigger className="w-[280px]" aria-label="Moving to another billing period">
                  <SelectValue>{current.label}</SelectValue>
                </SelectTrigger>
                <SelectContent align="end" className="w-[320px]">
                  {ALIGNMENTS.map(alignment => (
                    <SelectItem key={alignment.value} value={String(alignment.value)}>
                      <div className="flex flex-col gap-0.5 py-0.5">
                        <span className="text-[13px] font-medium">{alignment.label}</span>
                        <span className="text-xs text-muted-foreground">{alignment.hint}</span>
                      </div>
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            ) : (
              <Skeleton className="h-8 w-[280px]" />
            )}
          </SettingsRow>
        </SettingsRowGroup>
      </SettingsSection>
    </div>
  )
}

export default PlanChangesTab
