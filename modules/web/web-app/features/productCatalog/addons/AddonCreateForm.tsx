import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import {
  Input,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  SidePanel,
  SidePanelBody,
  SidePanelFooter,
  SidePanelHeader,
  SidePanelSection,
  Switch,
  Tabs,
  TabsList,
  TabsTrigger,
  Textarea,
  cn,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { useId, useState } from 'react'
import { toast } from 'sonner'

import { FIELD_LABEL } from '@/components/form/fieldStyles'
import { NewChargeForm } from '@/features/plans/charges/ChargeForm'
import { ChargeSlotsContext } from '@/features/plans/charges/InlineChargeFields'
import {
  FIELD_BOX,
  FIELD_INPUT,
  FIELD_SELECT,
  PanelRow,
  PanelRows,
} from '@/features/plans/charges/fieldParts'
import {
  buildExistingProductRef,
  buildFeeStructure,
  buildNewProductRef,
  buildPriceInputs,
} from '@/features/pricing/conversions'
import { useQuery } from '@/lib/connectrpc'
import { rpcErrorMessage } from '@/lib/rpcError'
import { createAddOn, listAddOns } from '@/rpc/api/addons/v1/addons-AddOnsService_connectquery'
import { listProductFamilies } from '@/rpc/api/productfamilies/v1/productfamilies-ProductFamiliesService_connectquery'
import { BillingPeriod } from '@/rpc/api/shared/v1/shared_pb'
import { listTenantCurrencies } from '@/rpc/api/tenants/v1/tenants-TenantsService_connectquery'

import type { NewCharge } from '@/features/plans/charges/ChargeForm'
import type { AddOn } from '@/rpc/api/addons/v1/models_pb'

interface Props {
  /** The currency and billing period its first price starts in: the plan's, from a plan. */
  defaultCurrency?: string
  defaultCadence?: BillingPeriod
  /** The product line a new product goes to and its metric comes from: the plan's, from a plan. */
  familyLocalId?: string
  submitLabel: string
  onCancel: () => void
  onCreated: (addOn: AddOn) => void | Promise<unknown>
}

/**
 * "New add-on", in a side panel as the app's other creations: its first price (where it is sold
 * and how often), how it is sold, then its name and charge, as a plan prices one; the charge
 * form's Cancel and Create in the panel's footer. Other currencies and billing periods are priced
 * once created. Used from the Add-ons list and from a plan's "Add an add-on".
 */
export const AddonCreatePanel = ({
  defaultCurrency,
  defaultCadence = BillingPeriod.MONTHLY,
  familyLocalId,
  submitLabel,
  onCancel,
  onCreated,
}: Props) => {
  const queryClient = useQueryClient()
  const descriptionId = useId()
  // Where the charge form puts its actions: the panel's footer.
  const [footer, setFooter] = useState<HTMLElement | null>(null)
  // The rail, where the charge shows as it will on an invoice.
  const [rail, setRail] = useState<HTMLElement | null>(null)
  const [chargeDirty, setChargeDirty] = useState(false)
  const currencyId = useId()
  const familyId = useId()
  const selfServeId = useId()
  // "Up to n": typed freely, committed when left.
  const [maxDraft, setMaxDraft] = useState<string>()

  const currenciesQuery = useQuery(listTenantCurrencies)
  const currencies = currenciesQuery.data?.currencies ?? []
  const familiesQuery = useQuery(listProductFamilies)
  const families = [...(familiesQuery.data?.productFamilies ?? [])].sort((a, b) =>
    a.id > b.id ? 1 : -1
  )
  const [pickedCurrency, setCurrency] = useState<string>()
  const [pickedFamily, setFamily] = useState<string>()
  const [maxInstances, setMaxInstances] = useState<number | undefined>(1)
  const [selfServiceable, setSelfServiceable] = useState(false)
  const [description, setDescription] = useState('')

  const currency = pickedCurrency ?? defaultCurrency ?? currencies[0]
  const family = pickedFamily ?? familyLocalId ?? families[0]?.localId

  const create = useMutation(createAddOn)

  const submit = async ({ name, product, charge }: NewCharge) => {
    if (charge.included || !currency) return
    // Its first price; capacity levels beyond the first are not sold on an add-on.
    const [first] = buildPriceInputs(charge.pricingType, charge.formData, currency)
    if (!first) return
    try {
      const created = await create.mutateAsync({
        name,
        description: description.trim() || undefined,
        product: product ? buildExistingProductRef(product.id) : buildNewProductRef(name),
        feeStructure: buildFeeStructure(charge.feeType, charge.formData),
        prices: [first],
        selfServiceable,
        // Its seats are counted by their quantity: a subscription takes it once.
        maxInstancesPerSubscription: charge.feeType === 'slot' ? 1 : maxInstances,
        productFamilyLocalId: family,
        entitlements: [],
      })
      await queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({ schema: listAddOns.parent, cardinality: undefined }),
      })
      if (created.addOn) await onCreated(created.addOn)
    } catch (error) {
      toast.error(rpcErrorMessage(error, 'The add-on could not be created'))
    }
  }

  const perSubscription =
    maxInstances === undefined ? 'any' : maxInstances === 1 ? 'one' : 'several'
  const commitMax = () => {
    if (maxDraft === undefined) return
    setMaxInstances(Math.max(2, parseInt(maxDraft, 10) || 2))
    setMaxDraft(undefined)
  }

  // The panel's own sections around the charge's: where its first price is sold, then how the
  // add-on is sold and described.
  // Price's first row: the currency the amounts below are in.
  const currencyRow = (
    <PanelRow label="Currency" hint="Others are priced once it is created" htmlFor={currencyId}>
      <Select value={currency} onValueChange={setCurrency}>
        <SelectTrigger id={currencyId} className={FIELD_SELECT}>
          <SelectValue placeholder="Currency" />
        </SelectTrigger>
        <SelectContent>
          {currencies.map(c => (
            <SelectItem key={c} value={c}>
              {c}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </PanelRow>
  )
  // In How it is sold, after who adds it: what customers read in their portal.
  const descriptionField = (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={descriptionId} className={FIELD_LABEL}>
        Description
      </label>
      <Textarea
        id={descriptionId}
        rows={2}
        placeholder="Optional, shown in the customer portal"
        value={description}
        onChange={e => setDescription(e.target.value)}
      />
    </div>
  )
  const sold = (
    <SidePanelSection title="How it is sold">
      <PanelRows>
        <PanelRow label="Per subscription" hint="One charging per seat is taken once" wide>
          <div className="flex items-center gap-2">
            <Tabs
              value={perSubscription}
              onValueChange={next =>
                setMaxInstances(
                  next === 'one'
                    ? 1
                    : next === 'several'
                      ? Math.max(maxInstances ?? 0, 2)
                      : undefined
                )
              }
              className="min-w-0 flex-1"
            >
              <TabsList variant="field" aria-label="Per subscription" className="flex w-full">
                <TabsTrigger value="one" className="min-w-0 flex-1">
                  One
                </TabsTrigger>
                <TabsTrigger value="several" className="min-w-0 flex-1">
                  Up to
                </TabsTrigger>
                <TabsTrigger value="any" className="min-w-0 flex-1">
                  Any
                </TabsTrigger>
              </TabsList>
            </Tabs>
            {perSubscription === 'several' && (
              <div className={cn(FIELD_BOX, 'w-16')}>
                <Input
                  type="number"
                  min={2}
                  aria-label="At most, per subscription"
                  value={maxDraft ?? String(maxInstances ?? 2)}
                  onChange={e => setMaxDraft(e.target.value)}
                  onBlur={commitMax}
                  onKeyDown={e => e.key === 'Enter' && commitMax()}
                  className={cn(
                    FIELD_INPUT,
                    'h-full border-0 p-0 shadow-none focus-visible:ring-0'
                  )}
                />
              </div>
            )}
          </div>
        </PanelRow>
        {/* What it changes and where: the add-on listed in the customer portal, to add there. */}
        <PanelRow
          label="Self-serve"
          hint="Customers can add it from their portal."
          htmlFor={selfServeId}
        >
          <div className="flex h-8 items-center sm:justify-end">
            <Switch
              id={selfServeId}
              checked={selfServiceable}
              onCheckedChange={setSelfServiceable}
            />
          </div>
        </PanelRow>
      </PanelRows>
      {descriptionField}
    </SidePanelSection>
  )
  // Where a new product goes, when there is more than one product line.
  const details = families.length > 1 && (
    <SidePanelSection title="Product line">
      <PanelRows>
        <PanelRow label="Product line" hint="Where a new product goes" htmlFor={familyId}>
          <Select value={family} onValueChange={setFamily}>
            <SelectTrigger id={familyId} className={FIELD_SELECT}>
              <SelectValue placeholder="Product line" />
            </SelectTrigger>
            <SelectContent>
              {families.map(f => (
                <SelectItem key={f.localId} value={f.localId}>
                  {f.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </PanelRow>
      </PanelRows>
    </SidePanelSection>
  )

  return (
    <SidePanel
      open
      onOpenChange={open => !open && onCancel()}
      size="lg"
      // Closing with something typed or set asks first.
      dirty={
        chargeDirty ||
        description.trim() !== '' ||
        selfServiceable ||
        maxInstances !== 1 ||
        pickedCurrency !== undefined ||
        pickedFamily !== undefined
      }
    >
      <SidePanelHeader
        title="New add-on"
        description="An extra a customer can add to their subscription."
      />
      <SidePanelBody
        // "On the invoice": the preview brings its own title.
        rail={<div ref={setRail} className="flex flex-col gap-3" />}
      >
        {currency ? (
          // The charge as the "Configure price" panel lays one out: its name, Price and Billing,
          // then the add-on's own sections; its Cancel and Create in the panel's footer.
          <ChargeSlotsContext.Provider value={{ footer, rail, panel: true }}>
            <NewChargeForm
              layout="sections"
              onDirtyChange={setChargeDirty}
              identityTitle="Details"
              createLabel="New add-on"
              // An add-on sells a product: a new one made with it, or one of the catalog reused.
              identityHint={({ name, product }) =>
                product
                  ? `An add-on selling “${product.name}”, with its features.`
                  : name
                    ? `A new add-on, “${name}”. Its product is added to the catalog with it.`
                    : 'Name the new add-on, or pick a product of the catalog for it to sell.'
              }
              sections={{
                priceRows: currencyRow,
                after: (
                  <>
                    {sold}
                    {details}
                  </>
                ),
              }}
              currency={currency}
              cadence={defaultCadence}
              familyLocalId={family}
              anyFamily
              creditPack
              namePlaceholder="Add-on name, e.g. Priority support"
              context={`First price · ${currency}`}
              submitLabel={submitLabel}
              pending={create.isPending}
              onCancel={onCancel}
              onSubmit={submit}
            />
          </ChargeSlotsContext.Provider>
        ) : (
          !currenciesQuery.isLoading && (
            <SidePanelSection>
              <p className="text-[13px] text-muted-foreground">
                Add a currency to your account first.
              </p>
            </SidePanelSection>
          )
        )}
      </SidePanelBody>
      <SidePanelFooter>
        <div ref={setFooter} className="flex items-center gap-2" />
      </SidePanelFooter>
    </SidePanel>
  )
}
