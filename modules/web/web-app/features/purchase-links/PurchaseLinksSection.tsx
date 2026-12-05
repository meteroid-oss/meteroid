import { useMutation } from '@connectrpc/connect-query'
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  Badge,
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  Label,
  Switch,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
  cn,
} from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import {
  ArchiveIcon,
  Link2,
  MoreVerticalIcon,
  PencilIcon,
  PlusIcon,
  RefreshCwIcon,
  TagIcon,
} from 'lucide-react'
import { useState } from 'react'
import { toast } from 'sonner'

import { CopyToClipboardButton } from '@/components/CopyToClipboard'
import {
  FrameEmpty,
  FrameFooter,
  framedTable,
} from '@/features/customers/cards/ContainedTableSection'
import { FrameEmptyState, TabFrame } from '@/features/customers/cards/TabSection'
import {
  useIsDraftVersion,
  usePlanOverview,
  usePlanWithVersion,
} from '@/features/plans/hooks/usePlan'
import { billsNothing } from '@/features/plans/storefront/planPrice'
import { ADD_BUTTON, ROW_MENU } from '@/features/pricing/lines/editorStyles'
import { PurchaseLinkDialog } from '@/features/purchase-links/PurchaseLinkDialog'
import { UtmLinkDialog } from '@/features/purchase-links/UtmLinkDialog'
import { invalidatePurchaseLinks } from '@/features/purchase-links/utils'
import { entitlementCodes, useEntitlement } from '@/hooks/useEntitlement'
import { usePermissions } from '@/hooks/usePermissions'
import { useQuery } from '@/lib/connectrpc'
import { PlanStatus, PlanType } from '@/rpc/api/plans/v1/models_pb'
import {
  archivePurchaseLink,
  listPurchaseLinks,
  regeneratePurchaseLinkUrl,
} from '@/rpc/api/purchaselinks/v1/purchaselinks-PurchaseLinksService_connectquery'
import { AllowedBuyerTypes, PurchaseLink } from '@/rpc/api/purchaselinks/v1/purchaselinks_pb'
import { parseAndFormatDate } from '@/utils/date'

type OpenDialog =
  | { kind: 'edit'; link?: PurchaseLink }
  | { kind: 'utm'; link: PurchaseLink }
  | { kind: 'regenerate'; link: PurchaseLink }
  | { kind: 'archive'; link: PurchaseLink }

export const PurchaseLinksSection = () => {
  const { plan } = usePlanWithVersion()
  const isDraft = useIsDraftVersion()

  if (!plan || isDraft || plan.planType === PlanType.CUSTOM) return null
  return (
    <PurchaseLinks
      planId={plan.id}
      planActive={plan.planStatus === PlanStatus.ACTIVE}
      planIssuesLicense={plan.issuesLicense}
    />
  )
}

const PurchaseLinks = ({
  planId,
  planActive,
  planIssuesLicense,
}: {
  planId: string
  planActive: boolean
  planIssuesLicense: boolean
}) => {
  const queryClient = useQueryClient()
  const canManage = usePermissions().has('catalog:manage')
  const licensingEnabled = useEntitlement(entitlementCodes.LICENSING)
  const [includeArchived, setIncludeArchived] = useState(false)
  const [dialog, setDialog] = useState<OpenDialog>()
  const close = () => setDialog(undefined)

  const query = useQuery(listPurchaseLinks, { planId, includeArchived })
  const links = query.data?.links ?? []
  // The options the active version sells in some currency; every one when it bills nothing.
  const overview = usePlanOverview()
  const options = (overview?.options ?? []).filter(
    option =>
      !!overview &&
      (billsNothing(overview) || overview.pricedOptions.some(p => p.optionId === option.id))
  )
  const optionName = (alias: string) =>
    overview?.options.find(option => option.alias === alias)?.name ?? alias

  const onError = (fallback: string) => (err: { rawMessage?: string }) =>
    toast.error(err.rawMessage || fallback)

  const regenerate = useMutation(regeneratePurchaseLinkUrl, {
    onSuccess: () => {
      void invalidatePurchaseLinks(queryClient)
      toast.success('New URL issued')
      close()
    },
    onError: onError('Could not regenerate the URL'),
  })

  const archive = useMutation(archivePurchaseLink, {
    onSuccess: () => {
      void invalidatePurchaseLinks(queryClient)
      toast.success('Purchase link archived')
      close()
    },
    onError: onError('Could not archive the purchase link'),
  })

  const pendingLink =
    dialog?.kind === 'regenerate' || dialog?.kind === 'archive' ? dialog.link : undefined

  const newLink = canManage && planActive && (
    <Button
      type="button"
      variant="secondary"
      size="sm"
      hasIcon
      className={cn('h-7 pl-1.5 pr-2.5', ADD_BUTTON)}
      onClick={() => setDialog({ kind: 'edit' })}
    >
      <PlusIcon size={14} />
      New purchase link
    </Button>
  )

  return (
    <div className="flex flex-col gap-3">
      {query.isLoading ? null : links.length === 0 && !includeArchived ? (
        <TabFrame>
          <FrameEmptyState
            icon={Link2}
            title="No purchase links yet"
            description={
              planActive
                ? 'Each purchase creates a customer and a subscription to this plan.'
                : 'Publish the plan to create one.'
            }
            action={newLink}
          />
        </TabFrame>
      ) : (
        <div className={framedTable}>
          {links.length === 0 ? (
            <FrameEmpty>No purchase link, archived or not.</FrameEmpty>
          ) : (
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Name</TableHead>
                  <TableHead>URL</TableHead>
                  <TableHead className="text-right whitespace-nowrap">Started</TableHead>
                  <TableHead className="text-right whitespace-nowrap">Completed</TableHead>
                  <TableHead className="whitespace-nowrap">Created</TableHead>
                  <TableHead className="w-px" />
                </TableRow>
              </TableHeader>
              <TableBody>
                {links.map(link => (
                  <TableRow key={link.id} className={link.archivedAt ? 'opacity-60' : undefined}>
                    <TableCell>
                      <div className="flex items-center gap-2">
                        <span className="font-medium truncate max-w-[200px]" title={link.name}>
                          {link.name}
                        </span>
                        {link.option !== undefined && (
                          <Badge variant="secondary" size="sm">
                            {optionName(link.option)}
                          </Badge>
                        )}
                        {link.listed && (
                          <Badge variant="secondary" size="sm">
                            Listed
                          </Badge>
                        )}
                        {link.allowCouponCodes && (
                          <Badge variant="secondary" size="sm">
                            Coupons
                          </Badge>
                        )}
                        {link.couponCode && (
                          <Badge variant="secondary" size="sm" title="Coupon applied at purchase">
                            {link.couponCode}
                          </Badge>
                        )}
                        {link.offerId && (
                          <Badge variant="secondary" size="sm" title="Offer applied at purchase">
                            {link.offerName ?? 'Offer'}
                          </Badge>
                        )}
                        {link.appliedArchived && !link.archivedAt && (
                          <Badge variant="warning" size="sm">
                            {link.offerId ? 'Offer archived' : 'Coupon archived'}
                          </Badge>
                        )}
                        {link.allowedBuyerTypes !== AllowedBuyerTypes.ALL && (
                          <Badge variant="secondary" size="sm">
                            {link.allowedBuyerTypes === AllowedBuyerTypes.COMPANIES_ONLY
                              ? 'Companies'
                              : 'Individuals'}
                          </Badge>
                        )}
                        {link.archivedAt && (
                          <Badge variant="secondary" size="sm">
                            Archived
                          </Badge>
                        )}
                      </div>
                    </TableCell>
                    <TableCell className="max-w-[280px]">
                      {link.archivedAt ? (
                        <span className="text-xs text-muted-foreground">—</span>
                      ) : (
                        <div className="flex items-center gap-1">
                          <CopyToClipboardButton
                            text={link.url}
                            className="inline-block max-w-[240px] font-mono"
                          />
                          <TooltipProvider>
                            <Tooltip>
                              <TooltipTrigger asChild>
                                <button
                                  type="button"
                                  className={ROW_MENU}
                                  aria-label={`Copy campaign link for ${link.name}`}
                                  onClick={() => setDialog({ kind: 'utm', link })}
                                >
                                  <TagIcon size={14} />
                                </button>
                              </TooltipTrigger>
                              <TooltipContent>Copy campaign link…</TooltipContent>
                            </Tooltip>
                          </TooltipProvider>
                        </div>
                      )}
                    </TableCell>
                    <TableCell className="text-right tabular-nums">{link.startedCount}</TableCell>
                    <TableCell className="text-right tabular-nums">{link.completedCount}</TableCell>
                    <TableCell className="whitespace-nowrap tabular-nums text-muted-foreground">
                      {parseAndFormatDate(link.createdAt)}
                    </TableCell>
                    <TableCell className="w-px">
                      {canManage && !link.archivedAt && (
                        <DropdownMenu>
                          <DropdownMenuTrigger asChild>
                            <button
                              type="button"
                              className={ROW_MENU}
                              aria-label={`Actions for ${link.name}`}
                            >
                              <MoreVerticalIcon size={14} />
                            </button>
                          </DropdownMenuTrigger>
                          <DropdownMenuContent align="end">
                            <DropdownMenuItem onClick={() => setDialog({ kind: 'edit', link })}>
                              <PencilIcon size={14} className="mr-2" /> Edit
                            </DropdownMenuItem>
                            <DropdownMenuItem onClick={() => setDialog({ kind: 'utm', link })}>
                              <TagIcon size={14} className="mr-2" /> Copy campaign link…
                            </DropdownMenuItem>
                            <DropdownMenuItem
                              onClick={() => setDialog({ kind: 'regenerate', link })}
                            >
                              <RefreshCwIcon size={14} className="mr-2" /> Regenerate URL
                            </DropdownMenuItem>
                            <DropdownMenuSeparator />
                            <DropdownMenuItem
                              className="text-destructive focus:text-destructive"
                              onClick={() => setDialog({ kind: 'archive', link })}
                            >
                              <ArchiveIcon size={14} className="mr-2" /> Archive
                            </DropdownMenuItem>
                          </DropdownMenuContent>
                        </DropdownMenu>
                      )}
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          )}
          <FrameFooter>
            {newLink}
            <div className="ml-auto flex items-center gap-2">
              <Switch
                id="purchase-links-archived"
                checked={includeArchived}
                onCheckedChange={setIncludeArchived}
              />
              <Label
                htmlFor="purchase-links-archived"
                className="text-xs font-normal text-muted-foreground"
              >
                Show archived
              </Label>
            </div>
          </FrameFooter>
        </div>
      )}

      {dialog?.kind === 'utm' && (
        <UtmLinkDialog url={dialog.link.url} name={dialog.link.name} onClose={close} />
      )}

      {dialog?.kind === 'edit' && (
        <PurchaseLinkDialog
          planId={planId}
          link={dialog.link}
          options={options}
          showListed={licensingEnabled || !!dialog.link?.listed}
          planIssuesLicense={planIssuesLicense}
          onCreated={created =>
            toast.success('Purchase link created', {
              action: {
                label: 'Copy campaign link…',
                onClick: () => setDialog({ kind: 'utm', link: created }),
              },
            })
          }
          onClose={close}
        />
      )}

      <AlertDialog open={!!pendingLink} onOpenChange={open => !open && close()}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {dialog?.kind === 'archive' ? 'Archive purchase link?' : 'Regenerate URL?'}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {dialog?.kind === 'archive'
                ? 'The link stops working and is hidden from licensed software. Purchases already started can still complete.'
                : 'The link gets a new URL and the current one stops working right away. Update every place it is shared.'}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              disabled={regenerate.isPending || archive.isPending}
              onClick={e => {
                e.preventDefault()
                if (!pendingLink) return
                if (dialog?.kind === 'archive') archive.mutate({ id: pendingLink.id })
                else regenerate.mutate({ id: pendingLink.id })
              }}
            >
              {dialog?.kind === 'archive' ? 'Archive link' : 'Regenerate URL'}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  )
}
