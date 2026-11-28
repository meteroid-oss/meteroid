import { useMutation } from '@connectrpc/connect-query'
import {
  Badge,
  Button,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'

import { GrantChips, useGrantNames } from '@/features/offers/GrantChips'
import {
  GRANT_KIND_LABELS,
  KIND_TONES,
  SUBSCRIPTION_GRANT_STATUS,
  grantDefinitionLabel,
  grantFromProto,
  windowLabel,
} from '@/features/offers/grants'
import { canEndGrant, grantSource } from '@/features/subscriptions/grantSource'
import { invalidateSubscriptionGrants } from '@/features/subscriptions/invalidateSubscriptionBilling'
import { useQuery } from '@/lib/connectrpc'
import { rpcErrorMessage } from '@/lib/rpcError'
import { formatDateOnly } from '@/lib/utils/date'
import { endGrant, listGrants } from '@/rpc/api/offers/v1/offers-OffersService_connectquery'
import { useConfirmationModal } from 'providers/ConfirmationProvider'

import { SubscriptionSectionCard } from './SubscriptionSectionCard'

import type { GrantForm } from '@/features/offers/grants'
import type { SubscriptionGrant } from '@/rpc/api/offers/v1/offers_pb'

interface Row {
  grant: SubscriptionGrant
  form: GrantForm
}

const Source = ({ grant }: { grant: SubscriptionGrant }) => {
  const { label, code, offerName } = grantSource(grant)
  return (
    <>
      {label}
      {code && (
        <>
          {' '}
          <code className="font-mono text-xs">{code}</code>
        </>
      )}
      {offerName && ` · ${offerName}`}
    </>
  )
}

/** What the subscription was given beside its plan: each grant, its dates and where it came from. */
export const SubscriptionGrantsSection = ({
  subscriptionId,
  canManage,
}: {
  subscriptionId: string
  canManage: boolean
}) => {
  const queryClient = useQueryClient()
  const showConfirmModal = useConfirmationModal()
  const query = useQuery(listGrants, { subscriptionId })
  const rows: Row[] = (query.data?.grants ?? []).flatMap(grant => {
    const form = grant.grant && grantFromProto(grant.grant)
    return form ? [{ grant, form }] : []
  })
  const names = useGrantNames(rows.map(row => row.form))

  const end = useMutation(endGrant, {
    onSuccess: async () => {
      await invalidateSubscriptionGrants(queryClient, subscriptionId)
      toast.success('Grant ended')
    },
    onError: error => toast.error(rpcErrorMessage(error, 'The grant could not be ended')),
  })

  if (rows.length === 0) return null

  const confirmEnd = ({ grant, form }: Row) =>
    showConfirmModal(
      () => grant.grant && end.mutate({ subscriptionId, grantId: grant.grant.id }),
      { header: 'End grant', message: grantDefinitionLabel(form, names) },
      { buttonLabel: 'End' }
    )

  return (
    <SubscriptionSectionCard title="Grants">
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>Grant</TableHead>
            <TableHead>From</TableHead>
            <TableHead>Ends</TableHead>
            <TableHead>Status</TableHead>
            <TableHead>Source</TableHead>
            {canManage && <TableHead />}
          </TableRow>
        </TableHeader>
        <TableBody>
          {rows.map(row => {
            const { grant, form } = row
            const status = SUBSCRIPTION_GRANT_STATUS[grant.status]
            return (
              <TableRow key={`${grant.applicationId}-${grant.grant?.id}`}>
                <TableCell>
                  <div className="flex items-center gap-2">
                    <GrantChips
                      chips={[
                        {
                          key: form.key,
                          label: GRANT_KIND_LABELS[form.kind],
                          tone: KIND_TONES[form.kind],
                        },
                      ]}
                    />
                    <span>{grantDefinitionLabel(form, names)}</span>
                  </div>
                </TableCell>
                <TableCell className="tabular-nums">{formatDateOnly(grant.from)}</TableCell>
                <TableCell className="tabular-nums">
                  {grant.until ? (
                    formatDateOnly(grant.until)
                  ) : (
                    <span className="text-muted-foreground">
                      {form.window.duration === 'invoices' ? windowLabel(form.window) : 'Never'}
                    </span>
                  )}
                </TableCell>
                <TableCell>
                  <Badge variant={status.tone} size="sm">
                    {status.label}
                  </Badge>
                </TableCell>
                <TableCell className="text-muted-foreground">
                  <Source grant={grant} />
                </TableCell>
                {canManage && (
                  <TableCell className="text-right">
                    {canEndGrant(grant) && (
                      <Button
                        size="sm"
                        variant="ghost"
                        disabled={end.isPending}
                        onClick={() => confirmEnd(row)}
                      >
                        End
                      </Button>
                    )}
                  </TableCell>
                )}
              </TableRow>
            )
          })}
        </TableBody>
      </Table>
    </SubscriptionSectionCard>
  )
}
