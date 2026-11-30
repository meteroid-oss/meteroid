import { rpcErrorReason } from '@/lib/rpcError'

export type FeatureErrorField = 'policy.atLimit' | 'code' | 'creditUnitId' | 'root'

// The server's `ErrorInfo.reason` of a refused feature write, by the field it is about.
const FIELD_OF_REASON = new Map<string, FeatureErrorField>([
  ['credit_rule_disagreement', 'policy.atLimit'],
  ['credit_overage_unpriced', 'policy.atLimit'],
  ['credit_deny_needs_enterprise', 'policy.atLimit'],
  ['credit_unit_archived', 'creditUnitId'],
  ['credit_unit_not_found', 'creditUnitId'],
  ['feature_code_taken', 'code'],
])

/** The field a refused feature write shows its reason on: the form itself when none fits. */
export function featureErrorField(error: unknown): FeatureErrorField {
  const reason = rpcErrorReason(error)
  return (reason && FIELD_OF_REASON.get(reason)) || 'root'
}
