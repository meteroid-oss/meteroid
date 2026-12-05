import { useMemo } from 'react'

import { CustomPropertyEntityType } from '@/rpc/api/customproperties/v1/models_pb'

import { AddFilterPopover } from './AddFilterPopover'
import { FilterChip } from './FilterChip'
import { AppFilter, FilterOp } from './filterTypes'
import { ResolvedField, useFilterFieldsQuery } from './useFilterFields'

/**
 * A page's own filter (a status, a type), bound to the state the page already keeps for it: the
 * chip reads `values` and writes back through `set`, so the page's request and URL stay as they
 * were. Empty `values` means the filter is off.
 */
export interface LocalFilter {
  field: ResolvedField
  values: string[]
  set: (values: string[]) => void
  /** The operator the chip shows; the field's first by default. */
  op?: FilterOp
  /**
   * The values the list opens on (every status but the ended ones): no chip while they're the
   * values, and removing the chip goes back to them. None: empty values mean the filter is off.
   */
  defaultValues?: string[]
}

const sameSet = (a: string[], b: string[]) =>
  a.length === b.length && a.every(value => b.includes(value))

/** Whether a page filter shows as a chip: it holds values, and not just its defaults. */
const isOn = (l: LocalFilter) =>
  l.values.length > 0 && !(l.defaultValues && sameSet(l.values, l.defaultValues))

/** A choice from a fixed list: one value (`equals`) or several (`in`). */
export const optionField = (
  field: string,
  label: string,
  options: { value: string; label: string; group?: string; outByDefault?: boolean }[],
  { multi = true, group = 'Filters' }: { multi?: boolean; group?: string } = {}
): ResolvedField => ({
  field,
  label,
  widget: 'select',
  ops: [multi ? 'in' : 'equals'],
  options,
  group,
})

interface Props {
  /** The entity whose native columns and custom properties can be filtered on. */
  entityType?: CustomPropertyEntityType
  /** The entity filters, as the request sends them (see `useRequestFilters`). */
  filters?: AppFilter[]
  onChange?: (filters: AppFilter[]) => void
  /** The page's own filters, listed first in the picker and as the first chips. */
  local?: LocalFilter[]
  /** Page fields whose filters travel in `filters`; the page maps them to its request itself. */
  localFields?: ResolvedField[]
  /** One heading for every entity field (native and custom) when the page adds its own. */
  entityGroup?: string
  /** The Filter button's own look (see `AddFilterPopover`). */
  triggerClassName?: string
}

/**
 * The toolbar's filters: one "Filter" entry point that stays in place, and a chip per active
 * filter after it. Fields are the page's own (`local`), then the entity's native columns and
 * the tenant's custom properties for `entityType`.
 */
export const FilterBar = ({
  entityType,
  filters = [],
  onChange,
  local = [],
  localFields,
  entityGroup,
  triggerClassName,
}: Props) => {
  const query = useFilterFieldsQuery(entityType)
  const isLoaded = query.isLoaded
  const localKeys = new Set(local.map(l => l.field.field))
  // `local` is rebuilt each render; its fields and their options, which may load later, are what matter.
  const localSignature = local
    .map(l =>
      [
        l.field.field,
        ...(l.field.options ?? []).map(o => `${o.value}=${o.label}`),
        // Its current values: the picker starts on them.
        `values=${l.values.join('|')}`,
      ].join()
    )
    .join('\u0000')
  const fields = useMemo(
    () => [
      // A page filter starts its picker where it stands, so adding it edits its values.
      ...local.map(l => ({ ...l.field, startValues: l.values })),
      ...(localFields ?? []),
      ...(entityGroup ? query.fields.map(f => ({ ...f, group: entityGroup })) : query.fields),
    ],
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [localSignature, localFields, entityGroup, query.fields]
  )
  const fieldByKey = new Map(fields.map(f => [f.field, f]))

  const all: AppFilter[] = [
    ...local
      .filter(isOn)
      .map(l => ({ field: l.field.field, op: l.op ?? l.field.ops[0], values: l.values })),
    ...filters,
  ]

  // Each page filter takes its values back from the list; the rest are the entity's.
  const update = (next: AppFilter[]) => {
    for (const l of local) {
      // Gone from the chips: back to the values the list opens on (none, for most).
      const values = next.find(f => f.field === l.field.field)?.values ?? l.defaultValues ?? []
      const current = l.values.join('\u0000')
      if (values.join('\u0000') !== current) l.set(values)
    }
    const entity = next.filter(f => !localKeys.has(f.field))
    if (onChange && JSON.stringify(entity) !== JSON.stringify(filters)) onChange(entity)
  }

  return (
    <div className="flex min-w-0 flex-wrap items-center gap-1.5">
      <AddFilterPopover
        fields={fields}
        triggerClassName={triggerClassName}
        // A page filter is one chip: picking it again edits that chip rather than adding one.
        onAdd={filter =>
          update(
            localKeys.has(filter.field)
              ? [...all.filter(f => f.field !== filter.field), filter]
              : [...all, filter]
          )
        }
      />
      {all.map((filter, i) => (
        <FilterChip
          key={`${filter.field}-${i}`}
          filter={filter}
          field={fieldByKey.get(filter.field)}
          loaded={isLoaded}
          onChange={next => update(all.map((f, j) => (j === i ? next : f)))}
          onRemove={() => update(all.filter((_, j) => j !== i))}
        />
      ))}
    </div>
  )
}
