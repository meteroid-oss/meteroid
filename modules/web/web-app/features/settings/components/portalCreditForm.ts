import { z } from 'zod'

import type {
  InvoicingEntity,
  InvoicingEntityData,
} from '@/rpc/api/invoicingentities/v1/models_pb'

export const portalCreditSchema = z.object({
  portalTopUpEnabled: z.boolean(),
  portalAutoTopUpEnabled: z.boolean(),
  portalSpendLimitsEnabled: z.boolean(),
  portalSpendLimitStops: z.boolean(),
})

export type PortalCreditValues = z.infer<typeof portalCreditSchema>

type PortalCreditField = keyof PortalCreditValues

type StoredPortalCredit = Pick<InvoicingEntity, 'id' | PortalCreditField>

export const portalCreditValues = (entity: StoredPortalCredit | undefined) =>
  entity
    ? {
        portalTopUpEnabled: entity.portalTopUpEnabled,
        portalAutoTopUpEnabled: entity.portalAutoTopUpEnabled,
        portalSpendLimitsEnabled: entity.portalSpendLimitsEnabled,
        portalSpendLimitStops: entity.portalSpendLimitStops,
      }
    : undefined

export const portalCreditUpdate = (
  values: PortalCreditValues
): Pick<InvoicingEntityData, PortalCreditField> => ({
  portalTopUpEnabled: values.portalTopUpEnabled,
  portalAutoTopUpEnabled: values.portalAutoTopUpEnabled,
  portalSpendLimitsEnabled: values.portalSpendLimitsEnabled,
  portalSpendLimitStops: values.portalSpendLimitStops,
})
