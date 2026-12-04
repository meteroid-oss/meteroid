import { zodResolver } from '@hookform/resolvers/zod'
import { createFormControl } from 'react-hook-form'
import { describe, expect, it } from 'vitest'

import { PortalAccess } from '@/rpc/api/selfserve/v1/policy_pb'

import { portalAccountSchema, portalAccountUpdate, portalAccountValues } from './portalAccountForm'

import type { PortalAccountValues } from './portalAccountForm'

type Stored = NonNullable<Parameters<typeof portalAccountValues>[0]>

const account = (
  actions: Stored['actions'] = {},
  spendLimitStops = false
): Stored => ({
  actions: {
    managePaymentMethods: PortalAccess.ALLOWED,
    editBillingDetails: PortalAccess.ALLOWED,
    topUp: PortalAccess.HIDDEN,
    autoTopUp: PortalAccess.HIDDEN,
    spendLimits: PortalAccess.HIDDEN,
    ...actions,
  },
  spendLimitStops,
})

// Drives the form as PortalAccountSettings does: reset only when a stored value changes (its
// effect dependency). `_getDirty` is what useForm derives `formState.isDirty` from.
const settingsForm = () => {
  const form = createFormControl<PortalAccountValues>({
    resolver: zodResolver(portalAccountSchema),
  })
  let snapshot: string | undefined
  const render = (loaded: Stored | undefined) => {
    const values = portalAccountValues(loaded)
    const next = JSON.stringify(values)
    if (next !== snapshot) {
      snapshot = next
      form.reset(values)
    }
  }
  const submit = () =>
    new Promise<ReturnType<typeof portalAccountUpdate>>((resolve, reject) =>
      form
        .handleSubmit(
          values => resolve(portalAccountUpdate(values)),
          errors => reject(errors)
        )()
        .catch(reject)
    )
  return { form, render, submit }
}

describe('portal account settings form', () => {
  it('keeps a change across refetches of the same settings, and saves it', async () => {
    const { form, render, submit } = settingsForm()
    render(account())
    expect(form.getValues('topUp')).toBe(PortalAccess.HIDDEN)

    form.setValue('topUp', PortalAccess.ALLOWED, { shouldDirty: true })
    render(account())
    render(account())

    expect(form.getValues('topUp')).toBe(PortalAccess.ALLOWED)
    expect(form.control._getDirty()).toBe(true)
    await expect(submit()).resolves.toEqual({
      actions: {
        managePaymentMethods: PortalAccess.ALLOWED,
        editBillingDetails: PortalAccess.ALLOWED,
        topUp: PortalAccess.ALLOWED,
        autoTopUp: PortalAccess.HIDDEN,
        spendLimits: PortalAccess.HIDDEN,
      },
      spendLimitStops: false,
    })
  })

  it('hides a stored credit action', async () => {
    const { form, render, submit } = settingsForm()
    render(account({ spendLimits: PortalAccess.ALLOWED }))
    form.setValue('spendLimits', PortalAccess.HIDDEN, { shouldDirty: true })
    render(account({ spendLimits: PortalAccess.ALLOWED }))

    expect(form.control._getDirty()).toBe(true)
    await expect(submit()).resolves.toMatchObject({
      actions: { spendLimits: PortalAccess.HIDDEN },
    })
  })

  it('saves the stop setting with spend limits', async () => {
    const { form, render, submit } = settingsForm()
    render(account({ spendLimits: PortalAccess.ALLOWED }))
    form.setValue('spendLimitStops', true, { shouldDirty: true })

    await expect(submit()).resolves.toMatchObject({
      actions: { spendLimits: PortalAccess.ALLOWED },
      spendLimitStops: true,
    })
  })

  it('saves payment methods asked of the team', async () => {
    const { form, render, submit } = settingsForm()
    render(account())
    form.setValue('managePaymentMethods', PortalAccess.ASK_TEAM, { shouldDirty: true })

    await expect(submit()).resolves.toMatchObject({
      actions: {
        managePaymentMethods: PortalAccess.ASK_TEAM,
        editBillingDetails: PortalAccess.ALLOWED,
      },
    })
  })

  it('takes the saved values once the settings reload with them', () => {
    const { form, render } = settingsForm()
    render(account())
    form.setValue('autoTopUp', PortalAccess.ALLOWED, { shouldDirty: true })
    render(account({ autoTopUp: PortalAccess.ALLOWED }))

    expect(form.getValues('autoTopUp')).toBe(PortalAccess.ALLOWED)
    expect(form.control._getDirty()).toBe(false)
  })

  it('reads an action left unspecified as its default', () => {
    expect(
      portalAccountValues({
        actions: { managePaymentMethods: PortalAccess.UNSPECIFIED },
        spendLimitStops: false,
      })
    ).toEqual({
      managePaymentMethods: PortalAccess.ALLOWED,
      editBillingDetails: PortalAccess.ALLOWED,
      topUp: PortalAccess.HIDDEN,
      autoTopUp: PortalAccess.HIDDEN,
      spendLimits: PortalAccess.HIDDEN,
      spendLimitStops: false,
    })
  })
})

describe('saving', () => {
  it('takes the saved settings at once, so the bar does not offer Save again', () => {
    const { form, render } = settingsForm()
    render(account())
    form.setValue('topUp', PortalAccess.ALLOWED, { shouldDirty: true })
    form.reset(portalAccountValues(account({ topUp: PortalAccess.ALLOWED })))

    expect(form.control._getDirty()).toBe(false)
    expect(form.getValues('topUp')).toBe(PortalAccess.ALLOWED)
  })
})
