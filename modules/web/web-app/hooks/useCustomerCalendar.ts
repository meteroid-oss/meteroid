import { skipToken } from '@connectrpc/connect-query'

import { useQuery } from '@/lib/connectrpc'
import { customerToday } from '@/lib/utils/customerDay'
import { getCustomerById } from '@/rpc/api/customers/v1/customers-CustomersService_connectquery'
import { listInvoicingEntities } from '@/rpc/api/invoicingentities/v1/invoicingentities-InvoicingEntitiesService_connectquery'

/**
 * The timezone and today (yyyy-MM-dd) of a customer. `today` is undefined until the
 * customer has loaded, so a default is never taken from the wrong calendar.
 */
export const useCustomerCalendar = (customerId?: string) => {
  const customerQuery = useQuery(getCustomerById, customerId ? { id: customerId } : skipToken)
  const customer = customerQuery.data?.customer
  const timeZone = customer ? customer.timezone || 'UTC' : undefined
  return { timeZone, today: timeZone ? customerToday(timeZone) : undefined }
}

/**
 * The calendar of a customer, or, before one is picked, of the default invoicing entity, whose
 * timezone a new customer takes.
 */
export const useCustomerOrDefaultCalendar = (customerId?: string) => {
  const customer = useCustomerCalendar(customerId)
  const entitiesQuery = useQuery(listInvoicingEntities, customerId ? skipToken : {})
  if (customerId) return customer
  const entities = entitiesQuery.data?.entities
  const timeZone = entities
    ? entities.find(entity => entity.isDefault)?.timezone || 'UTC'
    : undefined
  return { timeZone, today: timeZone ? customerToday(timeZone) : undefined }
}
