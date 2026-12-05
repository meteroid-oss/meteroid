import { CreditPaidFeatures } from '@/features/entitlements/customer/CreditPaidFeatures'
import { EffectiveEntitlementsCard } from '@/features/entitlements/customer/EffectiveEntitlementsCard'
import { OverridesCard } from '@/features/entitlements/customer/OverridesCard'
import { CustomerFeatureRequestsCard } from '@/features/feature-requests/CustomerFeatureRequestsCard'
import { useQuery } from '@/lib/connectrpc'
import {
  getEffectiveEntitlements,
  listCreditPaidFeatures,
} from '@/rpc/api/entitlements/v1/entitlements-EntitlementsService_connectquery'

// One column: what the customer has, the overrides that change it, what they asked for, and what
// credit pays for.
export const CustomerEntitlementsTab = ({
  customerId,
  customerName,
  onViewCredit,
}: {
  customerId: string
  customerName: string
  onViewCredit?: () => void
}) => {
  const paid = useQuery(listCreditPaidFeatures, { customerId }).data?.features ?? []
  const entitlements = useQuery(getEffectiveEntitlements, { customerId }).data?.entitlements ?? []
  const creditPaid = new Set(paid.map(p => p.featureId))

  return (
    <div className="flex flex-col gap-10">
      <EffectiveEntitlementsCard
        customerId={customerId}
        customerName={customerName}
        creditPaid={creditPaid}
      />
      <OverridesCard customerId={customerId} />
      <CustomerFeatureRequestsCard customerId={customerId} />
      {onViewCredit && paid.length > 0 && (
        <CreditPaidFeatures
          customerId={customerId}
          entitlements={entitlements}
          paid={paid}
          onViewCredit={onViewCredit}
        />
      )}
    </div>
  )
}
