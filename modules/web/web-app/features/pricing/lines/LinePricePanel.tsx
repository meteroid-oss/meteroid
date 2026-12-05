import { create } from '@bufbuild/protobuf'
import { useMemo } from 'react'

import { metricUnitFromProto, unitPlural } from '@/features/billing/metrics/units'
import { useChargeLock } from '@/features/plans/charges/ChargeForm'
import { hasTerm } from '@/features/plans/currencies/priceCells'
import { useComponentMetric } from '@/features/plans/pricecomponents/componentRefs'
import { ConfigurePricePanel } from '@/features/pricing/configure/ConfigurePricePanel'
import { chargeOfPrice, lineKindLabel } from '@/features/pricing/configure/priceChoices'
import { oneAmount } from '@/features/pricing/lines/LinesTable'
import {
  addOnOtherPrices,
  addOnParameterization,
  addOnPriceIn,
} from '@/features/pricing/lines/addOnPrice'
import { lineKeys } from '@/features/quotes/editor/quoteV2'
import {
  deriveFeeType,
  planComponentDisplayPrice,
  pricingTransitions,
  requiresConfiguration,
} from '@/features/subscriptions/pricecomponents/PriceComponentsLogic'
import { formatUsage } from '@/lib/utils/numbers'
import { PriceComponentSchema } from '@/rpc/api/pricecomponents/v1/models_pb'

import type {
  ConfigurePriceProps,
  PanelResult,
} from '@/features/pricing/configure/ConfigurePricePanel'
import type { LineDetails, LineTarget } from '@/features/pricing/lines/LinesTable'
import type { AddOnSelection } from '@/features/pricing/lines/addOnPrice'
import type { PriceComponentsState } from '@/features/subscriptions/pricecomponents/PriceComponentsLogic'
import type { AddOn } from '@/rpc/api/addons/v1/models_pb'
import type { PriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'
import type { Price } from '@/rpc/api/prices/v1/models_pb'
import type { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'
import type { Dispatch, SetStateAction } from 'react'

// A line of the new subscription or the quote in the "Configure price" panel: what it bills now,
// the plan's price and the product's others beside it, and what the panel's result does to the
// editor's state (a custom price, a catalog price, its seats or level, its discount).

interface LinePricePanelProps {
  target: LineTarget
  subject: 'quote' | 'subscription' | 'phase'
  currency: string
  /** The cadence the deal bills on. */
  cadence: BillingPeriod
  planName?: string
  planComponents: PriceComponent[]
  pricing: PriceComponentsState
  setPricing: Dispatch<SetStateAction<PriceComponentsState>>
  addOns: AddOnSelection[]
  setAddOns: Dispatch<SetStateAction<AddOnSelection[]>>
  availableAddOns: AddOn[]
  /** A quote's line details: its discounts. */
  details?: LineDetails
  familyLocalId?: string
  onClose: () => void
}

export const LinePricePanel = (props: LinePricePanelProps) => {
  const { target, pricing, planComponents, availableAddOns, addOns } = props
  switch (target.kind) {
    case 'component': {
      const component = planComponents.find(c => c.id === target.componentId)
      return component ? <ComponentPanel {...props} component={component} /> : null
    }
    case 'extra': {
      return pricing.components.extra[target.index] ? (
        <ExtraPanel {...props} index={target.index} />
      ) : null
    }
    case 'addOn': {
      const addOn = availableAddOns.find(a => a.id === target.addOnId)
      const selection = addOns.find(a => a.addOnId === target.addOnId)
      return addOn && selection ? (
        <AddOnPanel {...props} addOn={addOn} selection={selection} />
      ) : null
    }
  }
}

/** A quote line's discount, as its details keep it. */
const lineDiscount = (details: LineDetails | undefined, key: string) =>
  details?.v2.lineDetails[key]?.discountPercent ?? ''

const setLineDiscount = (details: LineDetails | undefined, key: string, value: string) =>
  details?.setV2(prev => {
    const current = prev.lineDetails[key] ?? { description: '', discountPercent: '' }
    return {
      ...prev,
      lineDetails: { ...prev.lineDetails, [key]: { ...current, discountPercent: value } },
    }
  })

/** What the seats are called, as a row's label: "Seats", "Editors". */
const seatsLabel = (unit: string | undefined) => {
  const name = (unit || 'seat').trim()
  const plural = name.endsWith('s') ? name : `${name}s`
  return plural.charAt(0).toUpperCase() + plural.slice(1)
}

/** A seat price's limits, read off its price. */
const seatLimits = (price: Price | undefined): { min?: number; max?: number } =>
  price?.pricing.case === 'slotPricing'
    ? { min: price.pricing.value.minSlots, max: price.pricing.value.maxSlots }
    : {}

const ComponentPanel = ({
  component,
  subject,
  currency,
  cadence,
  planName,
  pricing,
  setPricing,
  details,
  onClose,
}: LinePricePanelProps & { component: PriceComponent }) => {
  const { feeType, structural, lock } = useChargeLock(component)
  const metric = useComponentMetric(structural.metricId)
  const override = pricing.components.overridden.find(o => o.componentId === component.id)
  const configuration = pricing.components.parameterized.find(p => p.componentId === component.id)
  const list = planComponentDisplayPrice(component, configuration, undefined, currency)
  const planCharge = list && chargeOfPrice(list, feeType, structural)
  const key = lineKeys.component(component.id)
  const usage = deriveFeeType(component) === 'usage'
  const levelUnits = unitPlural(metricUnitFromProto(metric))
  const levels =
    !override && feeType === 'capacity' && requiresConfiguration(component, pricing)
      ? component.prices.flatMap(price =>
          price.pricing.case === 'capacityPricing'
            ? [
                {
                  value: price.pricing.value.included,
                  label: `${formatUsage(Number(price.pricing.value.included))} ${levelUnits}`,
                  price,
                },
              ]
            : []
        )
      : undefined

  const apply = (result: PanelResult) => {
    setPricing(prev => {
      let next = prev
      const price = result.price
      if (price.kind === 'list') next = pricingTransitions.removeOverride(next, component.id)
      if (price.kind === 'new' || price.kind === 'existing')
        next = pricingTransitions.addOverride(next, component.id, {
          componentId: component.id,
          name: result.name,
          productId: component.productId,
          ...price.charge,
          priceId: price.kind === 'existing' ? price.price.id : undefined,
        })
      if (price.kind === 'unchanged' && override && result.name !== override.name)
        next = pricingTransitions.addOverride(next, component.id, {
          ...override,
          name: result.name,
        })
      const quantity = result.quantity
      if (quantity?.kind === 'seats')
        next = pricingTransitions.updateConfiguration(next, component.id, {
          initialSlotCount: quantity.value,
        })
      if (quantity?.kind === 'level' && quantity.value !== undefined && price.kind !== 'new')
        next = pricingTransitions.updateConfiguration(next, component.id, {
          committedCapacity: quantity.value,
        })
      return next
    })
    if (result.discount !== undefined) setLineDiscount(details, key, result.discount)
    onClose()
  }

  const props: ConfigurePriceProps = {
    name: override?.name || component.name,
    context: [lineKindLabel(feeType), planName].filter(Boolean).join(' · '),
    subject,
    currency,
    cadence: list && hasTerm(list) ? list.cadence : cadence,
    planCadence: cadence,
    feeType,
    lock: lock ?? { feeType },
    structural,
    product: { metric, metricId: structural.metricId, slotUnitName: structural.slotUnitName },
    productId: component.productId,
    // Its levels are chosen under the form, not listed as other prices.
    exclude: component.prices.map(p => p.id),
    current: override
      ? {
          charge: { feeType: override.feeType, formData: override.formData },
          label: override.priceId ? 'Catalog price' : 'Custom price',
          custom: true,
        }
      : planCharge && { charge: planCharge, label: "The plan's price", custom: false },
    list: list && { price: list, label: "The plan's price" },
    renamable: true,
    discount:
      subject === 'quote'
        ? usage
          ? undefined
          : { mode: 'line', value: lineDiscount(details, key) }
        : oneAmount(list)
          ? { mode: 'price' }
          : undefined,
    quantity:
      feeType === 'slot'
        ? {
            kind: 'seats',
            value: configuration?.initialSlotCount,
            unit: subject === 'phase' ? 'At least' : seatsLabel(structural.slotUnitName),
            hint:
              subject === 'phase'
                ? `${seatsLabel(structural.slotUnitName)} billed at least: more bill when more are used`
                : undefined,
            ...seatLimits(list),
          }
        : levels && levels.length > 1
          ? { kind: 'level', value: configuration?.committedCapacity, levels }
          : undefined,
    onReset: override
      ? () => {
          setPricing(prev => pricingTransitions.removeOverride(prev, component.id))
          onClose()
        }
      : undefined,
    onApply: apply,
    onClose,
  }
  return <ConfigurePricePanel {...props} />
}

const ExtraPanel = ({
  index,
  subject,
  currency,
  cadence,
  pricing,
  setPricing,
  details,
  familyLocalId,
  onClose,
}: LinePricePanelProps & { index: number }) => {
  const extra = pricing.components.extra[index]
  const metricId = extra.formData.metricId as string | undefined
  const slotUnitName = extra.formData.slotUnitName as string | undefined
  const metric = useComponentMetric(metricId)
  const key = lineKeys.extra(extra.name)
  const usage = extra.feeType === 'usage'
  return (
    <ConfigurePricePanel
      name={extra.name}
      context={`${lineKindLabel(extra.feeType)} · Added`}
      subject={subject}
      currency={currency}
      cadence={cadence}
      planCadence={cadence}
      feeType={extra.feeType}
      lock={extra.productId ? { feeType: extra.feeType } : undefined}
      structural={{ metricId, slotUnitName }}
      product={{ metric, metricId, slotUnitName }}
      productId={extra.productId}
      familyLocalId={familyLocalId}
      current={{
        charge: { feeType: extra.feeType, formData: extra.formData },
        label: extra.priceId ? 'Catalog price' : 'Its price',
        custom: false,
      }}
      // A quote knows an added line by its name (its order, description and discount).
      renamable={subject === 'subscription'}
      discount={
        subject === 'quote' && !usage
          ? { mode: 'line', value: lineDiscount(details, key) }
          : undefined
      }
      onApply={result => {
        const price = result.price
        const name = result.name
        if (price.kind === 'new' || price.kind === 'existing' || name !== extra.name)
          setPricing(prev =>
            pricingTransitions.updateExtra(prev, index, {
              ...extra,
              name,
              ...(price.kind === 'new' || price.kind === 'existing' ? price.charge : {}),
              priceId:
                price.kind === 'existing'
                  ? price.price.id
                  : price.kind === 'new'
                    ? undefined
                    : extra.priceId,
            })
          )
        if (result.discount !== undefined) setLineDiscount(details, key, result.discount)
        onClose()
      }}
      onClose={onClose}
    />
  )
}

const AddOnPanel = ({
  addOn,
  selection,
  subject,
  currency,
  cadence,
  setAddOns,
  details,
  onClose,
}: LinePricePanelProps & { addOn: AddOn; selection: AddOnSelection }) => {
  // The add-on bills its product its own way: a charge of that kind.
  const component = useMemo(
    () =>
      create(PriceComponentSchema, {
        id: addOn.id,
        name: addOn.name,
        productId: addOn.productId,
        prices: addOn.prices.length ? addOn.prices : addOn.price ? [addOn.price] : [],
        feeStructure: addOn.feeStructure,
      }),
    [addOn]
  )
  const { feeType, structural, lock } = useChargeLock(component)
  const metric = useComponentMetric(structural.metricId)
  const list = addOnPriceIn(addOn, currency, cadence)
  const bought = addOnPriceIn(addOn, currency, selection.parameterization?.billingPeriod ?? cadence)
  const key = lineKeys.addOn(addOn.id)
  const usage = feeType === 'usage'
  const maxInstances = addOn.maxInstancesPerSubscription ?? undefined
  const multiple = maxInstances === undefined || maxInstances > 1
  const override = selection.priceOverride

  const update = (patch: Partial<AddOnSelection>) =>
    setAddOns(prev => prev.map(a => (a.addOnId === addOn.id ? { ...a, ...patch } : a)))

  return (
    <ConfigurePricePanel
      name={override?.name ?? addOn.name}
      context={`Add-on · ${lineKindLabel(feeType)}`}
      subject={subject}
      currency={currency}
      cadence={cadence}
      planCadence={cadence}
      feeType={feeType}
      lock={lock ?? { feeType }}
      structural={structural}
      product={{ metric, metricId: structural.metricId, slotUnitName: structural.slotUnitName }}
      current={
        override
          ? {
              charge: { feeType: override.feeType, formData: override.formData },
              label: 'Custom price',
              custom: true,
            }
          : bought && {
              charge: chargeOfPrice(bought, feeType, structural),
              label: bought.id === list?.id ? "The add-on's price" : 'Catalog price',
              custom: false,
            }
      }
      list={list && { price: list, label: "The add-on's price" }}
      others={{
        label: 'Other prices of the add-on',
        prices: addOnOtherPrices(addOn, currency, list),
      }}
      renamable
      discount={
        subject === 'quote'
          ? usage
            ? undefined
            : { mode: 'line', value: lineDiscount(details, key) }
          : { mode: 'price' }
      }
      quantity={
        // A seat add-on has one instance billing its seats; others may have several.
        feeType === 'slot'
          ? {
              kind: 'seats',
              value: selection.parameterization?.initialSlotCount ?? seatLimits(list).min ?? 1,
              unit: seatsLabel(structural.slotUnitName),
              ...seatLimits(list),
            }
          : multiple
            ? { kind: 'count', value: selection.quantity ?? 1, max: maxInstances }
            : undefined
      }
      onReset={
        override
          ? () => {
              update({ priceOverride: undefined })
              onClose()
            }
          : undefined
      }
      onApply={result => {
        const price = result.price
        const patch: Partial<AddOnSelection> = {}
        const kept = selection.parameterization
        if (price.kind === 'list' || price.kind === 'existing') patch.priceOverride = undefined
        else if (price.kind === 'new') patch.priceOverride = { name: result.name, ...price.charge }
        else if (override && result.name !== override.name)
          patch.priceOverride = { ...override, name: result.name }
        // Another of the add-on's own prices is bought on its cadence; the seats go with any price.
        const parameterization = addOnParameterization(
          price.kind === 'existing'
            ? price.price.cadence
            : price.kind === 'unchanged'
              ? kept?.billingPeriod
              : undefined,
          result.quantity?.kind === 'seats' ? result.quantity.value : kept?.initialSlotCount
        )
        if (
          parameterization?.billingPeriod !== kept?.billingPeriod ||
          parameterization?.initialSlotCount !== kept?.initialSlotCount
        )
          patch.parameterization = parameterization
        if (result.quantity?.kind === 'count') patch.quantity = result.quantity.value
        if (Object.keys(patch).length) update(patch)
        if (result.discount !== undefined) setLineDiscount(details, key, result.discount)
        onClose()
      }}
      onClose={onClose}
    />
  )
}
