import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  Input,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Tabs,
  TabsList,
  TabsTrigger,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import SelectChevrons from '@ui/assets/select-chevrons.svg?react'
import { CheckIcon } from 'lucide-react'
import { useEffect, useState } from 'react'
import { useWatch } from 'react-hook-form'
import { Link } from 'react-router'
import { toast } from 'sonner'
import { z } from 'zod'

import { useModule } from '@/edition'
import { type PreviewTheme, resolvePreviewTheme } from '@/features/plans/storefront/previewTheme'
import { SEGMENTED_SMALL, SEGMENT_SMALL } from '@/features/pricing/lines/editorStyles'
import { useInvoicingEntity } from '@/features/settings/hooks/useInvoicingEntity'
import { useBasePath } from '@/hooks/useBasePath'
import { entitlementCodes, useGate } from '@/hooks/useEntitlement'
import { usePermissions } from '@/hooks/usePermissions'
import { useZodForm } from '@/hooks/useZodForm'
import { rpcErrorMessage } from '@/lib/rpcError'
import {
  BRAND_PRESETS,
  type PortalRoundness,
  type PortalThemeMode,
} from '@/pages/portal/experience/theme'
import {
  getInvoicingEntity,
  listInvoicingEntities,
  updateInvoicingEntity,
} from '@/rpc/api/invoicingentities/v1/invoicingentities-InvoicingEntitiesService_connectquery'

const HEX = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i
const ROUNDNESS: PortalRoundness[] = ['Sharp', 'Modern', 'Rounded']

const draftSchema = z.object({
  accent: z.string().regex(HEX),
  mode: z.enum(['light', 'dark']),
  roundness: z.enum(['Sharp', 'Modern', 'Rounded']),
})

/**
 * The Storefront preview's theme: an invoicing entity's Branding (the default entity's unless
 * another is picked), and a draft of it the toolbar edits and saves back to that entity.
 */
export const usePreviewBranding = () => {
  const queryClient = useQueryClient()
  const canManage = usePermissions().has('billing:settings:manage')
  const { entities, defaultEntity, setSelectedEntityId } = useInvoicingEntity()
  const [entityId, setEntityId] = useState<string>()
  const entity = entities.find(e => e.id === entityId) ?? defaultEntity

  // As the Branding tab: hidden without the portal or when unlisted, read-only when locked.
  const themingGate = useGate(entitlementCodes.BRANDED_EXPERIENCE)
  const themingShown = useModule('portal') !== undefined && themingGate !== 'hidden'
  const theming = themingGate === 'open'

  const saved = resolvePreviewTheme(entity, entity?.isDefault ? undefined : defaultEntity)
  const savedKey = `${entity?.id}|${saved.accent}|${saved.mode}|${saved.roundness}`

  const methods = useZodForm({ schema: draftSchema, defaultValues: saved })
  useEffect(() => {
    methods.reset(saved)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [savedKey])
  const [accent, mode, roundness] = useWatch({
    control: methods.control,
    name: ['accent', 'mode', 'roundness'],
  })
  const { isDirty, dirtyFields } = methods.formState

  const update = useMutation(updateInvoicingEntity)

  const save = methods.handleSubmit(async values => {
    if (!entity) return
    try {
      await update.mutateAsync({
        id: entity.id,
        data: {
          brandColor: dirtyFields.accent ? values.accent : undefined,
          portalThemeMode: theming && dirtyFields.mode ? values.mode : undefined,
          portalRoundness: theming && dirtyFields.roundness ? values.roundness : undefined,
        },
      })
      methods.reset(values)
      await Promise.all([
        queryClient.invalidateQueries({
          queryKey: createConnectQueryKey({ schema: listInvoicingEntities, cardinality: undefined }),
        }),
        queryClient.invalidateQueries({
          queryKey: createConnectQueryKey({ schema: getInvoicingEntity, cardinality: undefined }),
        }),
      ])
      toast.success('Branding updated')
    } catch (error) {
      toast.error(rpcErrorMessage(error, 'Failed to update branding'))
    }
  })

  const theme: PreviewTheme = { accent, mode, roundness }

  return {
    theme,
    entity,
    entities,
    selectEntity: setEntityId,
    /** Opens the Branding tab on the previewed entity. */
    openInBranding: () => entity && setSelectedEntityId(entity.id),
    themingShown,
    theming,
    canSave: canManage && !!entity,
    dirty: isDirty,
    saving: update.isPending,
    save: () => save(),
    reset: () => methods.reset(saved),
    setAccent: (value: string) => methods.setValue('accent', value, { shouldDirty: true }),
    setMode: (value: PortalThemeMode) => methods.setValue('mode', value, { shouldDirty: true }),
    setRoundness: (value: PortalRoundness) =>
      methods.setValue('roundness', value, { shouldDirty: true }),
  }
}

export type PreviewBranding = ReturnType<typeof usePreviewBranding>

/** The preview toolbar's quick controls for the draft: colour mode, roundness and accent. */
export const PreviewThemeControls = ({ branding }: { branding: PreviewBranding }) => {
  const { theme, themingShown, theming } = branding
  return (
    <>
      {themingShown && (
        <>
          <Tabs
            value={theme.mode}
            onValueChange={value => branding.setMode(value as PortalThemeMode)}
          >
            <TabsList aria-label="Theme" className={SEGMENTED_SMALL}>
              <TabsTrigger value="light" className={SEGMENT_SMALL} disabled={!theming}>
                Light
              </TabsTrigger>
              <TabsTrigger value="dark" className={SEGMENT_SMALL} disabled={!theming}>
                Dark
              </TabsTrigger>
            </TabsList>
          </Tabs>
          <Select
            value={theme.roundness}
            onValueChange={value => branding.setRoundness(value as PortalRoundness)}
            disabled={!theming}
          >
            <SelectTrigger
              aria-label="Roundness"
              title="Roundness"
              className="h-7 w-auto shrink-0 gap-1.5 px-2.5 text-xs"
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent align="end">
              {ROUNDNESS.map(value => (
                <SelectItem key={value} value={value}>
                  {value}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </>
      )}
      <AccentMenu theme={theme} onAccent={branding.setAccent} />
    </>
  )
}

/** The previewed entity (a select when there are several), and the draft's status and actions. */
export const PreviewBrandingBar = ({ branding }: { branding: PreviewBranding }) => {
  const basePath = useBasePath()
  const { entity, entities } = branding
  if (!entity) return null

  return (
    <div className="flex min-w-0 flex-wrap items-center gap-1.5">
      {entities.length > 1 && (
        <Select value={entity.id} onValueChange={branding.selectEntity}>
          <SelectTrigger
            aria-label="Invoicing entity"
            title="Invoicing entity"
            className="h-7 w-auto min-w-0 max-w-[200px] shrink-0 px-2.5 text-xs"
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="start">
            {entities.map(e => (
              <SelectItem key={e.id} value={e.id}>
                {e.legalName}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      )}
      <Button variant="ghost" size="sm" className="shrink-0 text-muted-foreground" asChild>
        <Link to={`${basePath}/settings/branding`} onClick={branding.openInBranding}>
          Branding
        </Link>
      </Button>
      <span className="min-w-0 flex-1" />
      {branding.dirty && (
        <>
          <span className="text-xs text-muted-foreground">Unsaved</span>
          <Button
            variant="ghost"
            size="sm"
            className="shrink-0"
            onClick={branding.reset}
            disabled={branding.saving}
          >
            Reset
          </Button>
          {branding.canSave && (
            <Button
              size="sm"
              className="min-w-0 max-w-full"
              onClick={branding.save}
              disabled={branding.saving}
            >
              <span className="truncate">
                {branding.saving ? 'Saving…' : `Save to ${entity.legalName} branding`}
              </span>
            </Button>
          )}
        </>
      )}
    </div>
  )
}

/** `#abc` → `#aabbcc`: the native colour input takes six digits only. */
const sixDigits = (hex: string) =>
  hex.length === 4 ? `#${[...hex.slice(1)].map(c => c + c).join('')}` : hex

/** The accent customers see: a portal preset (in the preview's mode), or any hex colour. */
const AccentMenu = ({
  theme,
  onAccent,
}: {
  theme: PreviewTheme
  onAccent: (accent: string) => void
}) => {
  const current = BRAND_PRESETS.find(
    preset => preset[theme.mode].toLowerCase() === theme.accent.toLowerCase()
  )
  const label = current?.label ?? theme.accent.toUpperCase()
  const [hex, setHex] = useState(theme.accent)
  useEffect(() => {
    setHex(theme.accent)
  }, [theme.accent])

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          hasIcon
          title={`Accent: ${label}`}
          aria-label={`Accent: ${label}`}
          // Its swatch only: the bar stays on one line beside the selects; the name is in the menu.
          className="shrink-0 gap-1.5 px-2"
        >
          <Swatch color={theme.accent} />
          <SelectChevrons aria-hidden className="shrink-0" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="end"
        className="max-h-[min(420px,var(--radix-dropdown-menu-content-available-height))] w-60 overflow-y-auto"
      >
        <DropdownMenuLabel className="text-xs font-normal text-muted-foreground">
          Accent
        </DropdownMenuLabel>
        {BRAND_PRESETS.map(preset => (
          <DropdownMenuItem
            key={preset.key}
            onSelect={() => onAccent(preset[theme.mode].toUpperCase())}
          >
            <Swatch color={preset[theme.mode]} />
            <span className="flex-1">{preset.label}</span>
            {preset.key === current?.key && (
              <CheckIcon size={14} className="text-muted-foreground" />
            )}
          </DropdownMenuItem>
        ))}
        <DropdownMenuSeparator />
        {/* Typing stays in the input: the menu's typeahead would move focus to an item. */}
        <div
          className="flex items-center gap-2 px-2 pb-1.5 pt-1"
          onKeyDown={event => {
            if (event.key !== 'Escape') event.stopPropagation()
          }}
        >
          <label
            className="relative size-7 shrink-0 cursor-pointer overflow-hidden rounded-md border border-border"
            title="Custom colour"
            style={{ background: theme.accent }}
          >
            <input
              type="color"
              value={sixDigits(theme.accent)}
              onChange={event => onAccent(event.target.value.toUpperCase())}
              className="absolute -inset-2 h-[200%] w-[200%] cursor-pointer opacity-0"
            />
          </label>
          <Input
            value={hex}
            onChange={event => {
              const value = event.target.value.trim()
              setHex(value)
              if (HEX.test(value)) onAccent(value.toUpperCase())
            }}
            aria-label="Hex colour"
            className="h-7 w-28 font-mono text-xs uppercase"
          />
        </div>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

const Swatch = ({ color }: { color: string }) => (
  <span
    aria-hidden
    className="size-3 shrink-0 rounded-full shadow-[inset_0_0_0_0.5px_rgb(127_127_127/0.4)]"
    style={{ background: color }}
  />
)
