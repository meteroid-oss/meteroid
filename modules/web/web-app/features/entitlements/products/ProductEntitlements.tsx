import { skipToken } from '@connectrpc/connect-query'
import { Badge, Input, Tabs, TabsList, TabsTrigger, cn } from '@md/ui'
import { ChevronDown, ChevronRight } from 'lucide-react'
import { ReactElement, ReactNode, useMemo, useState } from 'react'

import { FRAME_RULE } from '@/features/customers/cards/ContainedTableSection'
import { FrameSkeleton, TabFrame } from '@/features/customers/cards/TabSection'
import { clausesOf, resolvedEntitlementValue } from '@/features/entitlements/model'
import { productGroups } from '@/features/entitlements/productGroups'
import { plainValue } from '@/features/entitlements/rows/grantDisplay'
import { fieldTabsFor } from '@/features/pricing/lines/editorStyles'
import { useResourceTypes } from '@/features/resources/hooks'
import { useQuery } from '@/lib/connectrpc'
import { listAddOns } from '@/rpc/api/addons/v1/addons-AddOnsService_connectquery'
import { listFeatures } from '@/rpc/api/entitlements/v1/entitlements-EntitlementsService_connectquery'
import {
  type Feature,
  FeatureStatus,
  type ResolvedEntitlement,
  type ResolvedOrigin,
} from '@/rpc/api/entitlements/v1/models_pb'
import { listPriceComponents } from '@/rpc/api/pricecomponents/v1/pricecomponents-PriceComponentsService_connectquery'

/** How the owner holds a product: in its price, without a price, or through add-ons. */
export type Holding =
  { kind: 'priced' } | { kind: 'included' } | { kind: 'addOns'; names: string[] }

/**
 * How a plan version holds each product: its charges' products, then its add-ons'. With
 * `selectedAddOnIds` (a quote or a subscription being built) only those add-ons count.
 */
export const useHeldProducts = (
  planVersionId: string | undefined,
  selectedAddOnIds?: string[],
  extraProductIds: string[] = []
) => {
  const components =
    useQuery(listPriceComponents, planVersionId ? { planVersionId } : skipToken).data?.components ??
    []
  const addOns =
    useQuery(listAddOns, planVersionId ? { planVersionId } : skipToken).data?.addOns ?? []
  const held = new Map<string, Holding>()
  for (const c of components) {
    if (c.productId) held.set(c.productId, { kind: c.feeStructure ? 'priced' : 'included' })
  }
  for (const id of extraProductIds) if (!held.has(id)) held.set(id, { kind: 'included' })
  for (const a of addOns) {
    if (selectedAddOnIds && !selectedAddOnIds.includes(a.id)) continue
    const current = held.get(a.productId)
    if (current && current.kind !== 'addOns') continue
    held.set(a.productId, {
      kind: 'addOns',
      names: [...(current?.kind === 'addOns' ? current.names : []), a.name],
    })
  }
  return held
}

/** One attribute value a preview is evaluated with, e.g. `tenant.environment` = `sandbox`. */
export type Preview = { key: string; value: string } | undefined

/** The attribute most conditioned defaults read, with its declared values: what "Preview as" offers. */
export function usePreviewAttribute(features: Feature[]) {
  const { types } = useResourceTypes()
  return useMemo(() => {
    const keys = features.flatMap(f => f.defaults.flatMap(r => Object.keys(clausesOf(r.condition))))
    const counts = new Map<string, number>()
    keys.forEach(k => counts.set(k, (counts.get(k) ?? 0) + 1))
    const key = [...counts.entries()].sort((a, b) => b[1] - a[1])[0]?.[0]
    if (!key) return undefined
    const [code, attribute] = key.split('.')
    const values = types.find(t => t.code === code)?.attributes[attribute]?.values ?? []
    return values.length ? { key, values } : undefined
  }, [features, types])
}

/** Every live feature of the tenant, with its defaults. */
export function useCatalogFeatures() {
  const query = useQuery(listFeatures, {
    pagination: { page: 0, perPage: 500 },
    statuses: [FeatureStatus.ACTIVE],
  })
  return { features: query.data?.features ?? [], isLoading: query.isLoading }
}

const ANY = '__any__'

/** A default of `reach` in effect under the preview: one whose condition it meets, else one without. */
const defaultRow = (f: Feature, reach: 'held' | 'everyone', preview: Preview) => {
  const rows = f.defaults.filter(
    r => (r.entity?.EntityId.case === 'featureEveryoneId') === (reach === 'everyone')
  )
  const met = preview
    ? rows.find(r => clausesOf(r.condition)[preview.key]?.includes(preview.value))
    : undefined
  return met ?? rows.find(r => Object.keys(clausesOf(r.condition)).length === 0)
}

/** The catalog default shown for a feature: where held first, else for everyone. */
const catalogDefault = (f: Feature, reach: 'held' | 'everyone', preview: Preview) => {
  const everyone = defaultRow(f, 'everyone', preview)
  const row = reach === 'everyone' ? everyone : (defaultRow(f, 'held', preview) ?? everyone)
  return row ? plainValue(row.value, f) : '—'
}

const originLabel = (origin: ResolvedOrigin | undefined) => {
  if (origin?.name) return origin.name
  switch (origin?.entity?.EntityId.case) {
    case 'featureEveryoneId':
      return 'Default for everyone'
    default:
      return 'Default'
  }
}

const EVERYONE = '__everyone__'

const ROW = 'h-10 border-t-[0.5px] border-foreground/[0.08]'
const SUBHEAD_ROW = cn(ROW, 'h-8 bg-foreground/[0.025]')
const SUBHEAD_TOGGLE =
  'flex w-full items-center gap-1.5 text-xs text-muted-foreground hover:text-foreground'

const holdingLabel = (h: Holding | undefined) => {
  if (!h) return 'Not available'
  if (h.kind === 'priced') return 'Priced'
  if (h.kind === 'included') return 'Included'
  return h.names.length === 1 ? `Add-on · ${h.names[0]}` : `Add-ons · ${h.names.join(', ')}`
}

type Props = {
  /** The owner's name in sentences: "Scale". */
  ownerName: string
  held: Map<string, Holding>
  resolved: ResolvedEntitlement[] | undefined
  isResolving: boolean
  preview: Preview
  onPreviewChange: (preview: Preview) => void
  /** Right of the search, at the toolbar's end: e.g. the owner's own "Add entitlement". */
  searchAction?: ReactNode
  /** Inside the frame, above the features: e.g. the ones the owner adds. */
  lead?: ReactNode
  /** The features folded under one row of this name, open while searching. */
  foldLabel?: string
}

/**
 * Features by product, each product with how the owner holds it (included, priced, through an
 * add-on, or not), each feature with the catalog's default and the value resolved for the preview.
 * The resolution answers for held products; a feature reaching everyone shows in its own band.
 */
export const ProductEntitlements = ({
  ownerName,
  held,
  resolved,
  isResolving,
  preview,
  onPreviewChange,
  searchAction,
  lead,
  foldLabel,
}: Props) => {
  const [unfolded, setUnfolded] = useState(false)
  const { features, isLoading } = useCatalogFeatures()
  const attribute = usePreviewAttribute(features)
  const [search, setSearch] = useState('')
  const [closed, setClosed] = useState<Set<string>>(new Set())
  const [openGroups, setOpenGroups] = useState<Set<string>>(new Set())
  const byFeature = useMemo(
    () => new Map((resolved ?? []).map(r => [r.feature?.id ?? '', r])),
    [resolved]
  )

  const shown = useMemo(() => {
    const q = search.trim().toLowerCase()
    return q
      ? features.filter(f => f.name.toLowerCase().includes(q) || f.code.toLowerCase().includes(q))
      : features
  }, [features, search])
  // A feature reaching everyone shows in the band unless a held product lists it.
  const band = shown.filter(
    f => defaultRow(f, 'everyone', preview) && (!f.product || !held.has(f.product.id))
  )
  const inBand = new Set(band.map(f => f.id))
  const groups = productGroups(
    shown.filter(f => !inBand.has(f.id)),
    f => f.product
  )
  const heldGroups = groups.filter(g => !g.key || held.has(g.key))
  const notHeld = groups.filter(g => g.key && !held.has(g.key))
  // Folded: one row naming how many the owner holds, until opened or searched.
  const folded = !!foldLabel && !unfolded && !search.trim()
  const shownCount = band.length + heldGroups.reduce((n, g) => n + g.items.length, 0)

  const toggle = (key: string) =>
    setClosed(prev => {
      const next = new Set(prev)
      if (next.has(key)) next.delete(key)
      else next.add(key)
      return next
    })

  const valueOf = (
    f: Feature,
    isHeld: boolean
  ): { text: string; origin: string; strong: boolean } => {
    const r = byFeature.get(f.id)
    if (r && isHeld)
      return {
        text: plainValue(resolvedEntitlementValue(r), f),
        origin: originLabel(r.origin),
        strong: true,
      }
    return { text: isHeld ? 'Off' : 'Not held', origin: isHeld ? 'No row' : '', strong: false }
  }

  const bandValueOf = (f: Feature) => {
    if (byFeature.has(f.id)) return valueOf(f, true)
    return {
      text: catalogDefault(f, 'everyone', preview),
      origin: 'Default for everyone',
      strong: true,
    }
  }

  const row = (
    f: Feature,
    catalog: string,
    v: { text: string; origin: string; strong: boolean },
    suffix?: string,
    inGroup = false
  ) => (
    <tr key={f.id} className={ROW}>
      <th scope="row" className={cn(inGroup ? 'pl-14' : 'pl-[34px]', 'pr-3 text-left font-medium')}>
        {f.name}
        {suffix && <span className="text-xs font-normal text-muted-foreground"> · {suffix}</span>}
      </th>
      <td className="px-2.5 tabular-nums text-muted-foreground">{catalog}</td>
      <td className="px-2.5 pr-4 tabular-nums">
        <span className={cn(v.strong ? 'font-medium' : 'text-muted-foreground')}>
          {isResolving ? '…' : v.text}
        </span>
        {v.origin && <span className="ml-2 text-xs text-muted-foreground">{v.origin}</span>}
      </td>
    </tr>
  )

  /** `items`' rows, each group's features folded under one row, open while searching. */
  const grouped = (
    key: string,
    items: Feature[],
    render: (f: Feature, inGroup: boolean) => ReactElement
  ) => {
    const members = new Map<string, Feature[]>()
    for (const f of items) {
      if (f.group) members.set(f.group, [...(members.get(f.group) ?? []), f])
    }
    const placed = new Set<string>()
    return items.flatMap(f => {
      if (!f.group) return [render(f, false)]
      if (placed.has(f.group)) return []
      placed.add(f.group)
      const groupKey = `${key}:${f.group}`
      const isOpen = !!search.trim() || openGroups.has(groupKey)
      const toggleGroup = () =>
        setOpenGroups(prev => {
          const next = new Set(prev)
          if (next.has(groupKey)) next.delete(groupKey)
          else next.add(groupKey)
          return next
        })
      const list = members.get(f.group) ?? []
      return [
        <tr key={groupKey} className={ROW}>
          <th scope="row" colSpan={3} className="pl-[34px] pr-3 text-left font-normal">
            <button
              type="button"
              onClick={toggleGroup}
              aria-expanded={isOpen}
              className="flex items-center gap-2 text-muted-foreground hover:text-foreground"
            >
              {isOpen ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
              {f.group} · {list.length}
            </button>
          </th>
        </tr>,
        ...(isOpen ? list.map(m => render(m, true)) : []),
      ]
    })
  }

  return (
    <section className="flex flex-col gap-3">
      <div className="flex min-h-7 flex-wrap items-center justify-between gap-2">
        <Input
          value={search}
          onChange={e => setSearch(e.target.value)}
          placeholder={`Search ${features.length} features`}
          aria-label="Search features"
          className="h-8 w-56"
        />
        <div className="ml-auto flex items-center gap-3">
          {attribute && (
            <div className="flex items-center gap-2 text-xs text-muted-foreground">
              Preview as
              <Tabs
                value={preview?.value ?? ANY}
                onValueChange={v =>
                  onPreviewChange(v === ANY ? undefined : { key: attribute.key, value: v })
                }
              >
                <TabsList
                  variant="field"
                  aria-label="Preview as"
                  className={fieldTabsFor(attribute.values.length + 1)}
                >
                  <TabsTrigger value={ANY}>Any</TabsTrigger>
                  {attribute.values.map(v => (
                    <TabsTrigger key={v} value={v}>
                      {v}
                    </TabsTrigger>
                  ))}
                </TabsList>
              </Tabs>
            </div>
          )}
          {searchAction}
        </div>
      </div>

      {isLoading ? (
        <TabFrame>
          <FrameSkeleton rows={4} />
        </TabFrame>
      ) : (
        <div className={cn('overflow-x-auto rounded-lg border-[0.5px] bg-contained', FRAME_RULE)}>
          {lead}
          {foldLabel && (
            <button
              type="button"
              onClick={() => setUnfolded(v => !v)}
              aria-expanded={!folded}
              className="flex h-10 w-full items-center gap-1.5 px-3.5 text-left text-[13px] text-muted-foreground hover:text-foreground"
            >
              {folded ? <ChevronRight size={14} /> : <ChevronDown size={14} />}
              <span>{foldLabel}</span>
              <span className="tabular-nums text-faint-foreground">{shownCount}</span>
            </button>
          )}
          {!folded && (
            <table
              className={cn(
                'w-full min-w-[640px] border-collapse text-[13px]',
                foldLabel && 'border-t-[0.5px] border-foreground/[0.08]'
              )}
            >
              <thead>
                <tr className="h-8 text-left text-[13px] text-foreground/60">
                  <th scope="col" className="px-4 font-medium">
                    Feature
                  </th>
                  <th scope="col" className="w-36 px-2.5 font-medium">
                    Catalog default
                  </th>
                  <th scope="col" className="px-2.5 pr-4 font-medium">
                    On {ownerName}
                    {preview ? ` · ${preview.value}` : ''}
                  </th>
                </tr>
              </thead>
              {band.length > 0 && (
                <tbody>
                  <tr className={SUBHEAD_ROW}>
                    <th scope="rowgroup" colSpan={3} className="px-3.5 text-left font-normal">
                      <button
                        type="button"
                        onClick={() => toggle(EVERYONE)}
                        aria-expanded={!closed.has(EVERYONE)}
                        className={SUBHEAD_TOGGLE}
                      >
                        {closed.has(EVERYONE) ? (
                          <ChevronRight size={14} />
                        ) : (
                          <ChevronDown size={14} />
                        )}
                        <span>Reaches everyone</span>
                        <span className="tabular-nums text-faint-foreground">{band.length}</span>
                      </button>
                    </th>
                  </tr>
                  {!closed.has(EVERYONE) &&
                    grouped(EVERYONE, band, (f, inGroup) =>
                      row(
                        f,
                        catalogDefault(f, 'everyone', preview),
                        bandValueOf(f),
                        f.product?.name,
                        inGroup
                      )
                    )}
                </tbody>
              )}
              {heldGroups.map(g => {
                const isOpen = !closed.has(g.key)
                return (
                  <tbody key={g.key || 'none'}>
                    <tr className={SUBHEAD_ROW}>
                      <th scope="rowgroup" colSpan={3} className="px-3.5 text-left font-normal">
                        <button
                          type="button"
                          onClick={() => toggle(g.key)}
                          aria-expanded={isOpen}
                          className={SUBHEAD_TOGGLE}
                        >
                          {isOpen ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
                          <span>{g.name}</span>
                          <span className="tabular-nums text-faint-foreground">
                            {g.items.length}
                          </span>
                          <Badge
                            variant={
                              g.key && held.get(g.key)?.kind !== 'addOns' ? 'secondary' : 'outline'
                            }
                            size="sm"
                            className="ml-auto font-normal"
                          >
                            {g.key ? holdingLabel(held.get(g.key)) : 'Every customer'}
                          </Badge>
                        </button>
                      </th>
                    </tr>
                    {isOpen &&
                      grouped(g.key, g.items, (f, inGroup) =>
                        row(
                          f,
                          catalogDefault(f, 'held', preview),
                          valueOf(f, true),
                          undefined,
                          inGroup
                        )
                      )}
                  </tbody>
                )
              })}
              {notHeld.length > 0 && (
                <tbody>
                  <tr className={SUBHEAD_ROW}>
                    <th
                      scope="rowgroup"
                      colSpan={3}
                      className="px-3.5 pr-4 text-left text-xs font-normal text-muted-foreground"
                    >
                      {notHeld.length} products not on {ownerName}:{' '}
                      {notHeld.map(g => g.name).join(', ')}
                    </th>
                  </tr>
                </tbody>
              )}
            </table>
          )}
        </div>
      )}
    </section>
  )
}
