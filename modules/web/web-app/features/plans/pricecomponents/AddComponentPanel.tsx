import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import {
  Button,
  Form,
  Input,
  Label,
  SidePanel,
  SidePanelBody,
  SidePanelCancel,
  SidePanelFooter,
  SidePanelHeader,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { PackageIcon } from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'
import { useNavigate } from 'react-router'
import { toast } from 'sonner'

import { ChargeComposer } from '@/features/plans/charges/ChargeComposer'
import {
  PRESETS,
  chargeDefaults,
  compileCharge,
  decompileCharge,
} from '@/features/plans/charges/compile'
import { useChargeForm } from '@/features/plans/charges/useChargeForm'
import { usePlanWithVersion } from '@/features/plans/hooks/usePlan'
import { useCurrency } from '@/features/plans/pricecomponents/utils'
import {
  buildExistingProductRef,
  buildFeeStructure,
  buildNewProductRef,
  buildPriceInputs,
  wrapAsNewPriceEntries,
} from '@/features/pricing/conversions'
import {
  buildDefaults,
  extractStructuralInfo,
  protoFeeTypeToComponentFeeType,
} from '@/features/pricing/formData'
import { rpcErrorMessage } from '@/lib/rpcError'
import { getResolvedEntitlementsForPlanVersion } from '@/rpc/api/entitlements/v1/entitlements-EntitlementsService_connectquery'
import {
  createPriceComponent,
  listPriceComponents,
} from '@/rpc/api/pricecomponents/v1/pricecomponents-PriceComponentsService_connectquery'

import { ProductBrowser } from './ProductBrowser'

import type { ChargeShape, ChargeValues } from '@/features/plans/charges/compile'
import type { ProductWithPrice } from '@/rpc/api/products/v1/models_pb'

type PickedProduct = { kind: 'new'; name: string } | { kind: 'existing'; item: ProductWithPrice }

/**
 * Add a charge (route `add-component`): a large panel in two steps, the product, then the charge,
 * with Back between them. Each step brings its own body and pinned footer.
 */
export const AddComponentPanel = () => {
  const navigate = useNavigate()
  // The server takes new charges in the version currency; variants price the others.
  const currency = useCurrency()
  const [picked, setPicked] = useState<PickedProduct | null>(null)
  const [dirty, setDirty] = useState(false)

  return (
    <SidePanel open onOpenChange={open => !open && navigate('..')} size="lg" dirty={dirty}>
      {picked ? (
        <ChargeStep
          key={picked.kind === 'new' ? `new:${picked.name}` : picked.item.product?.id}
          picked={picked}
          currency={currency}
          onBack={() => {
            setPicked(null)
            setDirty(false)
          }}
          onDirtyChange={setDirty}
        />
      ) : (
        <ProductStep currency={currency} onPick={setPicked} onDirtyChange={setDirty} />
      )}
    </SidePanel>
  )
}

// --- Step 1: the product ---

const ProductStep = ({
  currency,
  onPick,
  onDirtyChange,
}: {
  currency: string
  onPick: (picked: PickedProduct) => void
  onDirtyChange: (dirty: boolean) => void
}) => {
  const [name, setName] = useState('')
  const createNew = () => name.trim() && onPick({ kind: 'new', name: name.trim() })
  const typed = !!name.trim()
  useEffect(() => {
    onDirtyChange(typed)
  }, [typed]) // eslint-disable-line react-hooks/exhaustive-deps

  return (
    <>
      <SidePanelHeader
        title="Add a charge"
        description="Choose the product this charge sells, or create one."
      />
      <SidePanelBody className="pt-5">
        <div className="space-y-6">
          <div className="space-y-2">
            <Label htmlFor="new-product-name">New product</Label>
            <Input
              id="new-product-name"
              placeholder="e.g. Platform, Seats, API calls"
              value={name}
              onChange={e => setName(e.target.value)}
              onKeyDown={e => e.key === 'Enter' && createNew()}
            />
          </div>
          <div className="space-y-2">
            <span className="text-xs font-medium text-muted-foreground">Or reuse a product</span>
            <ProductBrowser
              currency={currency}
              onSelect={item => onPick({ kind: 'existing', item })}
            />
          </div>
        </div>
      </SidePanelBody>
      <SidePanelFooter>
        <SidePanelCancel />
        <Button
          type="button"
          variant="primary"
          size="sm"
          data-panel-primary
          disabled={!typed}
          onClick={createNew}
        >
          Continue
        </Button>
      </SidePanelFooter>
    </>
  )
}

// --- Step 2: the charge ---

const DEFAULT_SHAPE = PRESETS[0].shape as ChargeShape

const ChargeStep = ({
  picked,
  currency,
  onBack,
  onDirtyChange,
}: {
  picked: PickedProduct
  currency: string
  onBack: () => void
  onDirtyChange: (dirty: boolean) => void
}) => {
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const { version } = usePlanWithVersion()

  const product = picked.kind === 'existing' ? picked.item.product : undefined
  const productName = product?.name ?? (picked.kind === 'new' ? picked.name : '')

  // A product reused starts from how its charges bill it, when they agree; never locked to it.
  const { initial } = useMemo(() => {
    if (!product || product.feeType === undefined) {
      return { initial: { shape: DEFAULT_SHAPE, values: chargeDefaults(DEFAULT_SHAPE) } }
    }
    const feeType = protoFeeTypeToComponentFeeType(product.feeType)
    const structural = extractStructuralInfo(feeType, product.feeStructure)
    const latestPrice =
      picked.kind === 'existing' ? (picked.item.latestPrice ?? undefined) : undefined
    const formData = buildDefaults(feeType, latestPrice, false, structural.usageModel)
    const initial = decompileCharge(feeType, {
      ...formData,
      metricId: structural.metricId,
      slotUnitName: structural.slotUnitName,
      quantityId: structural.quantityId,
      billingType: structural.billingType,
    })
    return { initial }
    // The step is keyed by product: it is computed once.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  const [shape, setShape] = useState<ChargeShape>(initial.shape)
  const [include, setInclude] = useState(false)
  const methods = useChargeForm({
    shape,
    defaultValues: initial.values,
    currency,
    newProduct: true,
  })
  // Something set: a value, another shape, or the product included without a price.
  const dirty = methods.formState.isDirty || shape !== initial.shape || include
  useEffect(() => {
    onDirtyChange(dirty)
  }, [dirty]) // eslint-disable-line react-hooks/exhaustive-deps

  const createComponent = useMutation(createPriceComponent, {
    onSuccess: () => {
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({ schema: listPriceComponents, cardinality: undefined }),
      })
      queryClient.invalidateQueries({
        queryKey: createConnectQueryKey({
          schema: getResolvedEntitlementsForPlanVersion.parent,
          cardinality: undefined,
        }),
      })
      navigate('..')
    },
    onError: error => toast.error(rpcErrorMessage(error, 'The charge could not be added')),
  })

  const submit = methods.handleSubmit(values => {
    if (!version?.id) return
    const compiled = compileCharge(shape, values as ChargeValues)
    const priceInputs = buildPriceInputs(compiled.pricingType, compiled.formData, currency)
    createComponent.mutate({
      planVersionId: version.id,
      name: productName,
      product: product ? buildExistingProductRef(product.id) : buildNewProductRef(productName),
      prices: wrapAsNewPriceEntries(priceInputs),
      feeStructure: buildFeeStructure(compiled.feeType, compiled.formData),
    })
  })

  const addIncluded = () => {
    if (!version?.id || !product) return
    createComponent.mutate({
      planVersionId: version.id,
      name: product.name,
      product: buildExistingProductRef(product.id),
      prices: [],
    })
  }

  return (
    <>
      <SidePanelHeader
        title="Add a charge"
        description="How many, how much and when: pick a preset or answer the three questions."
        onBack={onBack}
      />
      <SidePanelBody className="pt-5">
        <div className="space-y-5">
          <div className="flex items-center gap-3 rounded-lg border border-border bg-card px-3 py-2">
            <PackageIcon size={16} className="text-muted-foreground" />
            <div className="min-w-0 flex-1">
              <div className="truncate text-sm font-medium">{productName}</div>
              <div className="text-xs text-muted-foreground">
                {product ? 'Existing product' : 'New product'}
              </div>
            </div>
          </div>

          <Form {...methods}>
            <ChargeComposer
              shape={shape}
              onShapeChange={setShape}
              methods={methods}
              currency={currency}
              include={include}
              onIncludeChange={product ? setInclude : undefined}
            />
          </Form>
        </div>
      </SidePanelBody>
      <SidePanelFooter>
        <SidePanelCancel />
        <Button
          type="button"
          variant="primary"
          size="sm"
          data-panel-primary
          disabled={createComponent.isPending}
          onClick={include ? addIncluded : submit}
        >
          {include ? 'Add without price' : 'Add charge'}
        </Button>
      </SidePanelFooter>
    </>
  )
}
