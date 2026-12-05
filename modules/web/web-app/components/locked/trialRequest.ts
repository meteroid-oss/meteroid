import type { FeatureEntitlement } from '@/rpc/api/features/v1/features_pb'

export const DEFAULT_TRIAL_DAYS = 14

/** The features a trial of the product asks for: those locked, else all of it. */
export const trialFeatures = (
  entitlements: FeatureEntitlement[] | undefined,
  productCode: string | undefined
): FeatureEntitlement[] => {
  const ofProduct = (entitlements ?? []).filter(
    e => !!productCode && e.product?.code === productCode
  )
  const locked = ofProduct.filter(e => !e.enabled)
  return locked.length > 0 ? locked : ofProduct
}
