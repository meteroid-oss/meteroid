import type { NavIcon } from '@/components/layouts/TenantLayout/components/NavMain'
import type { ProductFeature } from '@/components/locked/products'
import type { MinimumComponentOption } from '@/features/billing/minimumCommitment'
import type { Values as AddCreditValues } from '@/features/credit/addCreditForm'
import type { PlanExtra } from '@/features/plans/MoreForPlan'
import type { StartPrices } from '@/features/plans/canvas/planLines'
import type { Denomination } from '@/features/plans/creditRule'
import type { PreviewTheme } from '@/features/plans/storefront/previewTheme'
import type { DiscountChoices } from '@/features/pricing/lines/DiscountMenu'
import type { AddOnSelection } from '@/features/pricing/lines/addOnPrice'
import type { QuoteScheduleState } from '@/features/quotes/editor/quoteSchedule'
import type { AttachmentState } from '@/features/quotes/editor/quoteV2'
import type { PortalAccountValues } from '@/features/settings/components/portalAccountForm'
import type { UsageProjection } from '@/features/subscriptions/PeriodUsageBar'
import type { KeyFact } from '@/features/subscriptions/SubscriptionKeyFacts'
import type { PriceComponentsState } from '@/features/subscriptions/pricecomponents/PriceComponentsLogic'
import type { ExpiryContext } from '@/features/subscriptions/subscriptionOverview'
import type { CreateCustomerSchema } from '@/lib/schemas/customers'
import type { EditPlanSchema } from '@/lib/schemas/plans'
import type { GeneralSettingsSchema } from '@/lib/schemas/settings'
import type { AddOn } from '@/rpc/api/addons/v1/models_pb'
import type { EmailKind } from '@/rpc/api/customeremails/v1/models_pb'
import type { CustomerBrief, CustomerPaymentMethod } from '@/rpc/api/customers/v1/models_pb'
import type { EventSummary } from '@/rpc/api/events/v1/events_pb'
import type { InvoiceAnnex } from '@/rpc/api/invoices/v1/models_pb'
import type { Offer } from '@/rpc/api/offers/v1/offers_pb'
import type {
  CreditUnitRule,
  MinimumCommitment,
  PlanOverview,
  PlanTrial,
  PlanVersion,
} from '@/rpc/api/plans/v1/models_pb'
import type { PriceComponent } from '@/rpc/api/pricecomponents/v1/models_pb'
import type { DetailedQuote, QuoteAttachment } from '@/rpc/api/quotes/v1/models_pb'
import type { RateCard, RateCardEntry } from '@/rpc/api/ratecards/v1/models_pb'
import type { PortalAssignmentSchema } from '@/rpc/api/selfserve/v1/policy_pb'
import type { PlanPhaseTemplateSchema, QuoteTerm } from '@/rpc/api/subscriptionphases/v1/models_pb'
import type { PendingScheduledEvent, Subscription } from '@/rpc/api/subscriptions/v1/models_pb'
import type { PendingInvoiceCredit } from '@/rpc/api/subscriptions/v1/subscriptions_pb'
import type { Wallet, WalletStatus, WalletSummary } from '@/rpc/api/wallets/v1/models_pb'
import type { SubscriptionDetails as PortalSubscriptionDetails } from '@/rpc/portal/subscription/v1/subscription_pb'
import type { Wallet as PortalWallet } from '@/rpc/portal/wallets/v1/models_pb'
import type { GetCreditOverviewResponse } from '@/rpc/portal/wallets/v1/wallets_pb'
import type { DescMethodUnary, MessageInitShape } from '@bufbuild/protobuf'
import type { LucideIcon } from 'lucide-react'
import type { ComponentType, Dispatch, ReactNode, SetStateAction } from 'react'
import type { Control } from 'react-hook-form'
import type { RouteObject } from 'react-router'

export interface CustomerDetailContext {
  customerId: string
}

/** The rows selected on the current page of the events table. */
export interface EventListSelectionContext {
  events: EventSummary[]
  clearSelection: () => void
}

/** An action on the selected events; the table offers selection while one is visible. */
export interface EventSelectionAction {
  id: string
  useVisible: () => boolean
  Action: ComponentType<EventListSelectionContext>
}

/** The event the detail dialog shows; `onDone` closes the dialog. */
export interface EventDetailActionsContext {
  event: EventSummary
  onDone: () => void
}

export interface PlanVersionContext {
  planId: string
  planVersionId: string
}

/** A product line's Storefront: its plans (every one, offered or not) and the preview currency. */
export interface StorefrontContext {
  familyId: string
  familyLocalId: string
  familyName: string
  plans: PlanOverview[]
  canEdit: boolean
  /** The currency the pricing page preview shows. */
  currency?: string
  /** The Branding (or its unsaved draft) the previews show customers' surfaces in. */
  previewTheme?: PreviewTheme
  /** The plan the portal preview shows a customer on (the preview's "On …" select). */
  customerPlanId?: string
}

/** One plan of a Storefront's list. */
export interface StorefrontPlanContext {
  familyId: string
  plan: PlanOverview
}

/** The plan a rollout would start from: its active version, by id and number. */
export interface PlanRolloutsContext {
  planId?: string
  activeVersionId?: string
  activeVersion?: number
}

/** Links into the new-rollout flow, prefilled for the plan. */
export interface PlanRolloutLinks {
  /** Moves the subscriptions left on older versions to the active one; unset when none is. */
  migrate?: { href: string; subscriptions?: number }
  /** Moves the plan's subscriptions to another plan, archiving it once scheduled. */
  retire: string
  /** Moves the subscriptions on other versions to the version given: a version just published. */
  migrateTo: (versionId: string) => string
}

/** Campaigns already recorded on customers, suggested when a purchase link is tagged. */
export interface CampaignSuggestions {
  useCampaigns: () => string[]
}

/** Carrying a plan's prices to its live subscriptions; unset links: no rollout can be planned. */
/** A page beside the Subscriptions list, as its tab; undefined while it isn't offered. */
export interface SubscriptionListTab {
  useTab: () => { value: string; label: string; path: string; count?: number } | undefined
}

export interface PlanRollouts {
  useLinks: (ctx: PlanRolloutsContext) => PlanRolloutLinks | undefined
}

/**
 * What a version's subscriptions bill in the phase starting `offsetMonths` after billing start
 * (default 0, the start) when it prices otherwise; none when no phase starts then.
 */
export interface PlanStartPricesSource {
  useStartPrices: (ctx: {
    planVersionId?: string
    offsetMonths?: number
  }) => StartPrices | undefined
  /** A draft's phase priced charge by charge on the plan page, in the option and currency shown. */
  usePhasePriceEditor?: (ctx: { planVersionId?: string; offsetMonths?: number }) => PhasePriceEditor
}

export interface PhasePriceEditor {
  /** A draft with that phase. */
  canEdit: boolean
  saving: boolean
  /** Opens the price form on the phase's price for the charge there. */
  edit: (componentId: string, optionId: string, currency: string) => void
  /** The list price there again. */
  toList: (componentId: string, optionId: string, currency: string) => void
  /** The open price form. */
  dialog: ReactNode
}

/** One of the plan's optional sections, as a card of "More for this plan"; none when it doesn't apply. */
export interface PlanDetailExtra {
  useExtra: (ctx: { planVersionId?: string }) => PlanExtra | undefined
}

/**
 * A quote's price schedule in its editor, before anything is saved: `value` is sent with the
 * quote (CreateQuote and UpdateQuote `schedule`), and priced live with it.
 */
/**
 * What a new subscription or quote bills from the start, its lines: what its phases build on and
 * compare with. The phases after the start can't price the fees added at the start.
 */
/**
 * The first phase's lines as its editor holds them: the phases after it bill these unless they
 * state otherwise, and are edited the same way.
 */
export interface PhaseBaseline {
  /** The plan's charges as bought in its option. */
  planComponents: PriceComponent[]
  pricing: PriceComponentsState
  addOns: AddOnSelection[]
  availableAddOns: AddOn[]
  /** Changes the first phase's lines: the prices a plan's ramp sets from the start go there. */
  setPricing?: Dispatch<SetStateAction<PriceComponentsState>>
  /** A quote's discount on a line, in percent, by line key (`c:`, `x:`, `a:`): sold so. */
  discounts?: Record<string, string>
}

/** Places in the lines' frame a module fills: its top, a row under the lines, the footer's end. */
export interface StartTargets {
  /** At the top of the first phase: its title and length. */
  header: HTMLElement | null
  /** In the first phase's discounts: the module's discount from the start, as rows. */
  band: HTMLElement | null
  /** In the first phase's foot, after its own adds. */
  footer: HTMLElement | null
  /** Offers the module's discount on the invoice in the first phase's discount menus. */
  setInvoiceDiscount: (open: (() => void) | undefined) => void
}

export interface QuotePhasesFieldContext {
  /** The draft edited, once saved. */
  quoteId?: string
  planVersionId?: string
  /** The quote's currency: list prices and generated phases are read in it. */
  currency?: string
  customerId?: string
  /** The plan option quoted, by alias. */
  option?: string
  /** The subscription's start (yyyy-MM-dd); unset: the day the quote is accepted. */
  startDate?: string
  /** The quote's lines, which the phases build on. */
  baseline?: PhaseBaseline
  /** In the lines' frame: a row under them and the footer's end, for a discount from the start. */
  startTargets?: StartTargets
  /** Picks when the subscription starts, in the lines' header. */
  startControl?: ReactNode
  /** Picks when it ends; shown with the start while there are no phases. */
  endControl?: ReactNode
  /** The last phase's end, its start `offsetMonths` from the billing start: the commitment's. */
  renderLastEnd?: (offsetMonths: number) => ReactNode
  /** The commitment's length from the billing start: a phase can't run past its end. */
  commitmentMonths?: number
  value: QuoteScheduleState
  onChange: (value: QuoteScheduleState) => void
  /** What each phase bills a month, the first included, as the phases are edited. */
  onFigures?: (figures: PhaseFigure[]) => void
}

/** A quote's contract term in its editor, among the subscription terms; saved with the quote. */
export interface QuoteTermFieldContext {
  /** Under the pricing, its length picked in the timeline: no switch and no length of its own. */
  embedded?: boolean
  /** The draft edited, once saved. */
  quoteId?: string
  value: QuoteScheduleState
  onChange: (value: QuoteScheduleState) => void
  /** Whole months between the start and end dates set, to start a new term from. */
  suggestedMonths?: number
  /** The quote's currency: a fixed termination fee is typed in it. */
  currency?: string
  /** A new quote's plan version: its default term fills the field. */
  prefillFrom?: string
  /** Why the term as typed can't be sent; unset once it can. */
  onIssue?: (issue: string | undefined) => void
}

/** The volume agreement a quote's subscription joins on conversion, edited with the quote. */
export interface QuoteVolumeAgreementContext {
  /** The quote's currency: only agreements in it can be joined. */
  currency?: string
  /** Unset: none. */
  value?: string
  onChange: (agreementId: string | undefined) => void
}

/** A new subscription's or quote's start offer: its plan, the catalog offer picked, the pick. */
export interface StartOfferChoicesContext {
  planId?: string
  /** The catalog offer taking the plan's place, once picked: no choice of its own. */
  pickedId?: string
  onPick: (offer: Offer) => void
}

/** The catalog's offers a new subscription or quote can take in place of its plan's start offer. */
export interface StartOfferCatalog {
  useChoices: (ctx: StartOfferChoicesContext) => DiscountChoices['offers']
}

/**
 * The phases a subscription being created starts with: unset `value` takes the plan version's
 * template; a value replaces it (`CreateSubscription.phases`), empty for none.
 */
/** What a phase bills a month, for a summary: before its minimum, and the minimum in force. */
export interface PhaseFigure {
  /** "Phase 2", or its own name. */
  label: string
  /** How long it lasts; none for the last, until changed. */
  months?: number
  /** Its recurring charges a month (major units); none while one can't be priced. */
  monthly?: string
  /**
   * What it invoices each period, by the period's months (12: each year's invoice), major units:
   * what the customer pays, where `monthly` averages it. None while a charge can't be priced.
   */
  invoiced?: { months: number; amount: string }[]
  /** Its own minimum (major units), none from it on (`ended`), or the one before it (`kept`). */
  minimum: { mode: 'kept' } | { mode: 'ended' } | { mode: 'amount'; amount: string }
  /** It also bills usage. */
  usage: boolean
  /** The plan it switches to, by name. */
  plan?: string
}

export interface SubscriptionScheduleFieldContext {
  planVersionId: string
  currency: string
  /** The customer billed, once picked. */
  customerId?: string
  /** The billing start (yyyy-MM-dd). */
  startDate?: string
  /** The plan option bought, by alias. */
  option?: string
  /** The day of the month it renews on; unset: the billing start's. */
  billingDayAnchor?: number
  /** The subscription's lines, which the phases build on. */
  baseline?: PhaseBaseline
  /** In the lines' frame: a row under them and the footer's end, for a discount from the start. */
  startTargets?: StartTargets
  /** Picks when the subscription starts, in the lines' header. */
  startControl?: ReactNode
  /** Picks when it ends; shown with the start while there are no phases. */
  endControl?: ReactNode
  value?: MessageInitShape<typeof PlanPhaseTemplateSchema>[]
  onChange: (phases?: MessageInitShape<typeof PlanPhaseTemplateSchema>[]) => void
  /** What each phase bills a month, the first included, as the phases are edited. */
  onFigures?: (figures: PhaseFigure[]) => void
  /**
   * Picks when it ends, counted from `from`: the first phase's length while it is the only one,
   * the last's as how the subscription ends (`ending`). In place of `endControl`.
   */
  renderEnd?: (from: Date, ending: boolean) => ReactNode
  /** The commitment's length from the billing start: a phase can't run past its end. */
  commitmentMonths?: number
}

/**
 * The contract term a subscription being created starts with: unset `value` takes the plan
 * version's default; a value replaces it (`CreateSubscription.term`), without `term` for none.
 */
export interface SubscriptionTermFieldContext {
  planVersionId: string
  currency: string
  value?: { term?: QuoteTerm }
  onChange: (value?: { term?: QuoteTerm }) => void
}

/** A catalog offer opened from the Offers page; unset `offerId`: a new one. */
export interface OfferEditorContext {
  offerId?: string
  onClose: () => void
}

/** A tab of the Offers page, after Offers and Coupons: a page of its own under the tenant. */
export interface OffersTab {
  label: string
  path: string
}

/** The plan's start offer in its editor: the catalog's part of it, after the core fields. */
export interface PlanTrialContext {
  planId: string
  trial?: PlanTrial
  readOnly: boolean
  onDone: () => void
}

export interface InvoicingEntityCreateContext {
  open: boolean
  setOpen: (open: boolean) => void
  setInvoicingEntity: (id: string) => void
}

export interface CustomerCreateFieldsContext {
  control: Control<CreateCustomerSchema>
}

/** The portal's cancel step for one subscription; `fallback` is the core confirmation. */
export type CancelFlowOutcome = 'saved' | 'contact_requested' | 'cancelled'

export interface PortalCancelFlowContext {
  open: boolean
  onClose: () => void
  subscriptionId: string
  planName: string
  periodEnd?: string
  /** The free plan the customer moves to once the subscription ends. */
  returnsTo?: string
  /** Called once the subscription is set to cancel or kept by an offer. */
  onDone: (outcome: CancelFlowOutcome, effectiveDate?: string) => void
  fallback: ReactNode
}

export interface SubscriptionDetailContext {
  customerId: string
  subscriptionId: string
}

/** The phase a subscription is in today, and the next one. */
export interface CurrentPhase {
  id: string
  label: string
  /** yyyy-MM-dd */
  from: string
  /** Exclusive; unset while it runs on. */
  until?: string
  /** Started inside a period. */
  prorated: boolean
  next?: { label: string; from: string }
}

/** A plan version's default term, read where a creation offers a term. */
export interface PlanTermSource {
  useDefaultTerm: (planVersionId: string | undefined) => QuoteTerm | undefined
}

/** What a phases module tells the core subscription page; the first one is used. */
export interface SubscriptionPhaseHooks {
  useCurrentPhase: (ctx: SubscriptionDetailContext) => CurrentPhase | undefined
  /** The contract's facts in the header, in place of the billing period's renewal; none without a term. */
  useContractFacts?: (ctx: SubscriptionDetailContext) => KeyFact[]
}

export interface SubscriptionEventsContext {
  subscription: Subscription
  pendingEvents: PendingScheduledEvent[]
}

/** The pending events a module's notice already tells of: the attention list shows no band of its own for them. */
export interface SubscriptionToldEvents {
  useToldEventIds: (ctx: SubscriptionEventsContext) => string[]
}

export interface NextInvoiceNoticeContext {
  subscriptionId: string
  currency: string
  /** The next invoice's billing date (yyyy-MM-dd), before the grace period moves its issue. */
  invoiceDate: string
}

export interface DetailTab<C> {
  /** Former ids of the tab: links naming one open it. */
  aliases?: string[]
  id: string
  label: string
  /** The core tab this one follows; module tabs without one follow the core content tabs. */
  after?: string
  useVisible: (ctx: C) => boolean
  Content: ComponentType<C>
}

/** An entry of an entity's action menu, opening a dialog rendered by the page. */
export interface DetailAction<C> {
  id: string
  label: string
  icon: LucideIcon
  useVisible: (ctx: C) => boolean
  Dialog: ComponentType<C & { onClose: () => void }>
}

export type SettingsSectionTitle =
  | 'Workspace'
  | 'Billing'
  | 'Customer experience'
  | 'Finance'
  | 'Integrations'
  | 'Data model'
  | 'Organization'
  | 'Advanced'

export interface SettingsTab {
  value: string
  label: string
  icon: LucideIcon
  section: SettingsSectionTitle
  /** The core tab of the section this one follows; by default it ends the section. */
  after?: string
  /** Read permission the tab requires; every member sees it when unset. */
  permission?: string
  useVisible: () => boolean
  Content: ComponentType
}

/** A tab inside a settings tab (Security, Accounting); tabs are sorted by `order`. */
export interface SettingsSubTab {
  value: string
  label: string
  order: number
  useVisible: () => boolean
  /** Shows the lock icon: the plan does not include the feature. */
  useLocked?: () => boolean
  Content: ComponentType
}

/** An entry of the sidebar's secondary navigation (footer), after the core entries. */
export interface NavSecondaryItem {
  title: string
  url: string
  icon: LucideIcon
  useVisible: () => boolean
}

/** An entry of a module's main navigation section. */
export interface NavMainItem {
  title: string
  url: string
  icon?: LucideIcon
  beta?: boolean
  new?: boolean
  /** Read permission the entry requires; of several, any one. */
  permission?: string | string[]
  /** Whether the entry shows, e.g. not behind a hidden gate; shown when unset. */
  useVisible?: () => boolean
  /** The gates opening it, any one: closed, the entry is left out. */
  gates?: string[]
  /** Title of the entry it follows, in its section (a core one, or another module's of the same title). */
  after?: string
  /** Other paths the entry stays selected on, e.g. a tab of its page that has its own URL. */
  also?: string[]
}

/** A product of our catalog a module owns: its icon in the More panel, and its entry page. */
export interface ProductEntry {
  /** The product's code in our catalog. */
  product: string
  icon: LucideIcon
  /** Relative to the tenant's base path. */
  url?: string
  /** What its page lists beyond the catalog's features: the product's capabilities as our screens
   * show them, included with the product. */
  highlights?: ProductFeature[]
}

/** A picture or short video of a product of our catalog, on its product page. */
export interface ProductMedia {
  /** The product's code in our catalog. */
  product: string
  kind: 'image' | 'video'
  src: string
  /** What it shows. */
  alt: string
  /** A video's still while it loads. */
  poster?: string
}

/** Features of our catalog asked for: a trial, or more of a limit. */
export interface OwnFeatureRequest {
  features: { code: string; value?: string; trialDays?: number }[]
  message: string
}

/** Where the organization asks Meteroid for features: Cloud, or the instance's license issuer. */
export interface OwnFeatureRequestChannel {
  /** Whether requests go through it here; undefined while unknown. */
  useAvailable: () => boolean | undefined
  /** Sends a request; rejects with the reason it was refused. */
  useSend: () => (request: OwnFeatureRequest) => Promise<unknown>
}

/**
 * A section of the sidebar's main navigation, outside Express organizations; hidden when no entry
 * is left. A section titled like a core folder (Billing, Catalog) adds its entries to that folder.
 */
export interface NavMainSection {
  title: string
  icon: NavIcon
  new?: boolean
  /** Title of the entry the section follows: a core entry or another module's section. */
  after: string
  items: NavMainItem[]
  /** What waits on the caller, by entry title. */
  useCounts?: () => Record<string, number>
  /** Whether the section shows at all, e.g. a module the tenant turned on; shown when unset. */
  useVisible?: () => boolean
}

/** An open entry as the sidebar reads it. */
export type NavMainItemState = NavMainItem

/** A section as the sidebar reads it: its open entries. */
export interface NavMainSectionState extends NavMainSection {
  items: NavMainItemState[]
  counts: Record<string, number>
}

/** A column of the customer list, after the name. */
export interface CustomerListColumn {
  id: string
  header: string
  /** Whether the rows of the page carry what the column shows. */
  isVisible: (rows: CustomerBrief[]) => boolean
  Cell: ComponentType<{ customer: CustomerBrief }>
}

export interface HelpTopicContext {
  /** Fills the feedback field, unless the user already typed in it. */
  prefill: (feedback: string) => void
}

/** A notice the help page shows above its content when opened with `?topic=<id>`. */
export interface HelpTopic {
  id: string
  Notice: ComponentType<HelpTopicContext>
}

/** The metrics core list pages ask a metric strip for. */
export type ListMetricKey = 'outstanding_ar' | 'active_subscriptions'

export interface ListMetricStripContext {
  metricKey: ListMetricKey
}

/** The annexes of a draft being edited; the form keeps them and sends the edited ones. */
export interface InvoiceEditAnnexesContext {
  invoiceId: string
  annexes: InvoiceAnnex[]
  /** A correction inherits its parent's annexes, which can be empty. */
  isCorrection: boolean
  /** Editing the annexes freezes the draft's lines, which a credit-priced draft refuses. */
  editable: boolean
  onChange: (annexes: InvoiceAnnex[]) => void
  /** Annexes rebuilt from the event stream, replacing the edited ones. */
  onRegenerated: (annexes: InvoiceAnnex[]) => void
}

export interface GeneralSettingsContext {
  control: Control<GeneralSettingsSchema>
}

export interface InvoiceSettingsContext {
  invoicingEntityId: string
}

export interface InvoiceDetailContext {
  invoiceId: string
}

/** Where a module edits the schedule of an email kind: the Emails view lists the kind only then. */
export interface CustomerEmailSchedule {
  kind: EmailKind
  /** Tenant-relative path of the page that edits it. */
  path: string
  /** Read permission the page requires; the kind is listed without its link otherwise. */
  permission?: string
}

export interface WalletContext {
  wallet: Wallet
}

/** A wallet's card on the customer's Credit tab. */
export interface CustomerWalletCardContext {
  /** Amounts print bare: the card's title and balance name the credit unit. */
  wallet: Wallet & { bareUnit?: boolean }
  paymentMethods: CustomerPaymentMethod[]
  canConfigure: boolean
}

/** What one subscription can spend of a wallet once every subscription's unbilled usage is paid. */
export interface ScopedWalletBalance {
  balance: bigint
  /** Its usage not invoiced yet that asks for credit, tax included. */
  unbilled: bigint
  /** Of `unbilled`, what no credit it can use pays. */
  uncovered: bigint
}

export interface WalletProjectionContext {
  wallet: Wallet
  /** The subscriptions drawing on the wallet whose usage is projected. */
  subscriptionIds: string[]
  /** Names each subscription's outcome when several are projected. */
  subscriptionLabel: (subscriptionId: string) => string
}

/** A module's live view of each wallet on the customer's Credit tab. */
export interface CustomerWalletLive {
  /** What the subscription can spend; unset until estimated, and without a subscription. */
  useScopedBalance: (
    wallet: Wallet,
    subscriptionId: string | undefined
  ) => ScopedWalletBalance | undefined
  /** The period's usage projected to its end; unset when it cannot be projected. */
  useProjection: (ctx: WalletProjectionContext) => UsageProjection | undefined
  /** Said after the balance, e.g. what access checks return at zero. */
  notes: (wallet: Wallet) => string[]
}

export interface WalletSettingsDialogContext {
  wallet: Wallet
  customerCurrency: string
  paymentMethods: CustomerPaymentMethod[]
  defaultPaymentMethodId?: string
  onClose: () => void
}

/** What a module puts in place of the core cancellation, e.g. ending a contract term early. */
export interface CancelOverride {
  confirmLabel?: string
  disabled?: boolean
  /** Replaces the core cancellation; unset keeps it, with the label above. */
  submit?: () => Promise<void>
}

/** The subscription's contract in its Cancel dialog, for the cancellation being chosen. */
export interface SubscriptionCancelContext {
  subscriptionId: string
  /** yyyy-MM-dd; unset while immediate or not picked yet. */
  endsOn?: string
  immediate: boolean
  reason: string
  /** Has the cancellation take effect on this day. */
  pickDate: (date: string) => void
  setOverride: (override?: CancelOverride) => void
}

export interface SubscriptionNoticesContext {
  subscription: Subscription
  /** The wallets the subscription draws on. */
  wallets: Wallet[]
  canManageWallets: boolean
  onAddCredit: (wallet: Wallet) => void
  onConfigureWallet: (wallet: Wallet) => void
}

/** A wallet's row in the subscription's Credit section. */
export interface SubscriptionCreditRowContext {
  wallet: Wallet
  subscriptionId: string
  /** What the next invoice bills of the subscription's usage this wallet pays. */
  periodUsage?: bigint
  periodEnd?: string
  asOf: Date
  /** Credit bought on unpaid invoices, funded once they are paid. */
  pending: PendingInvoiceCredit[]
  expiry: ExpiryContext
  /** Set when the row offers its own Add credit button. */
  addCredit?: () => void
}

/** A module's live view of the credit a subscription draws on. */
export interface SubscriptionCreditLive {
  /** Replaces the core row of each wallet. */
  Row: ComponentType<SubscriptionCreditRowContext>
  /** The customer's other subscriptions sharing this one's credit. */
  useSharedWith: (subscriptionId: string) => string[]
  /** The subscription's usage stops once the credit of `wallets` (its currency's) runs out: its price reads as prepaid. */
  prepaid: (subscriptionId: string, wallets: Wallet[]) => boolean
}

export interface PlanCreditRuleContext {
  control: Control<EditPlanSchema>
  /** The currencies and credit units the version charges usage in. */
  denominations: Denomination[]
  /** The rule in effect per credit unit; one a feature counted from the unit sets names it. */
  unitRules: CreditUnitRule[]
  /** The rule shown is the version's default, not chosen yet. */
  defaulted: boolean
}

export interface PlanMinimumCommitmentContext {
  planVersion: PlanVersion
  /** Opened on its own (a popover): a draft starts in the form, and saving or cancelling calls it. */
  onDone?: () => void
}

/** The minimum of a subscription or quote being created: the form keeps it and sends it. */
export interface MinimumCommitmentFieldContext {
  currency: string
  components: MinimumComponentOption[]
  planDefault?: MinimumCommitment
  override?: MinimumCommitment
  /** No minimum although the plan has one. */
  dropped: boolean
  onChange: (next: { override?: MinimumCommitment; dropped: boolean }) => void
  /** Quotes only override the plan's minimum, never drop it. */
  allowDrop: boolean
  /** Inline new-product extras can be scoped: the server resolves them at creation. */
  allowPending: boolean
  /** The plan's name, for where its minimum comes from ("From the Growth plan"). */
  planName?: string
  /** The period it is per, in a word ("month"); unset: "period". */
  period?: string
  /** Where its add goes while there is none (the phase's foot); unset: in its own place. */
  addTarget?: HTMLElement | null
}

/** A billable metric's breakdown key field, bound to the metric's create or edit form. */
export interface MetricBreakdownKeyContext {
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  control: Control<any>
  /** The event code whose properties the key is picked from. */
  eventCode: string
  /** `create` also covers a duplicated metric, whose key is copied from its source. */
  mode: 'create' | 'edit'
}

/** A rate card's sheet, price or cost card alike. */
export interface RateCardSheetContext {
  card: RateCard
  /** Refreshes the sheet's rates and history after a module wrote rates. */
  onRatesChanged: () => void
}

/** The rates table of a card's sheet, for a module annotating its rows. */
export interface RateCardRowsContext {
  cardId: string
  purpose: 'price' | 'cost'
  /** Unset while the card loads. */
  card?: RateCard
  /** The card's rates in force today, a line per key and currency. */
  rates: RateCardEntry[]
  /**
   * The values of the card's first dimension whose rows are loaded (`rates` holds theirs only):
   * empty when every row is, unset until the sheet knows the card's size.
   */
  firstValues?: string[]
  /** Refreshes the sheet's rates and history after a module wrote rates. */
  onRatesChanged: () => void
}

export type RateCardRowTone = 'neutral' | 'info' | 'warning' | 'destructive' | 'muted'

/** What a module says of one row of the rates table. */
export interface RateCardRowNote {
  /** A short status after the row's key, e.g. where its rate comes from. */
  badge?: { label: string; tone: RateCardRowTone; tooltip?: string }
  /** Muted, under the row's key. */
  aside?: ReactNode
  /** Muted, under a rate cell, by column: a currency code, or '' for a credit card's rate. */
  cells?: Record<string, ReactNode>
  /** The heading the row is listed under. */
  group?: string
  /** Entries of the row's menu, after History. */
  actions?: { label: string; onSelect: () => void; disabled?: boolean }[]
}

/** A filter of the rates table: a row passes when one of the chosen options matches its key. */
export interface RateCardRowFilter {
  id: string
  label: string
  options: { value: string; label: string }[]
  test: (key: string[], value: string) => boolean
  /** On a large card, whether a line (a value of the first dimension) passes. */
  testLine?: (line: string, value: string) => boolean
}

/** What a module says of a large card's line: the rows of one value of its first dimension. */
export interface RateCardLineNote {
  group?: string
  badge?: { label: string; tone: RateCardRowTone; tooltip?: string }
}

export interface RateCardRows {
  /** The note of the stored row of `key`, if any. */
  note: (key: string[]) => RateCardRowNote | undefined
  /** The note of a large card's line, before its rows are loaded. */
  line?: (value: string) => RateCardLineNote | undefined
  /** A value of a dimension in words, e.g. a token class. */
  valueName?: (dimension: string, value: string) => string | undefined
  /** Where a value of a dimension sorts, lowest first; unranked values follow by name. */
  valueRank?: (dimension: string, value: string) => number | undefined
  /** The order of the groups the notes name; others follow, by name. */
  groups?: string[]
  filters?: RateCardRowFilter[]
  /** What the actions open (their dialogs), rendered once with the sheet. */
  dialogs?: ReactNode
}

/** Annotations of the rates table's rows; `undefined` while loading or when it has none. */
export interface RateCardRowsSource {
  id: string
  useRows: (ctx: RateCardRowsContext) => RateCardRows | undefined
}

/** The new rate card dialog, for a module setting up a card its own way. */
export interface RateCardTemplatesContext {
  metricId: string
  purpose: 'price' | 'cost'
  /** The credit unit a price card is in; money when unset. */
  creditUnitId?: string
  /** Hands over the card set up, as the dialog's own creation does. */
  onCreated: (card: RateCard) => void
  onClose: () => void
}

/** The new metric form, for a module setting up a metric its own way. */
export interface MetricTemplatesContext {
  /** Leaves the form once the module set the metric up. */
  onDone: () => void
}

/** The quote editor, for templates: what it holds now, and loading a template into it. */
export interface QuoteTemplatesContext {
  /** The editor's state as a template payload (no customer, recipients, number or dates). */
  snapshot: () => unknown
  apply: (payload: unknown, template: { id: string; expiresAfterDays?: number }) => void
  isEdit: boolean
  /**
   * Where it renders: `menu` its entries, as a submenu of the editor's ⋯ menu (mounted while the
   * menu is open); `host` what must outlive that menu (a template asked for in the URL, the Save
   * as template dialog), mounted with the editor.
   */
  part: 'menu' | 'host'
}

/** The files attached to the quote being edited: the form keeps them and sends their ids. */
export interface QuoteAttachmentsFieldContext {
  attachments: AttachmentState[]
  /** Appends to the form's current files, however many uploads complete meanwhile. */
  onAdd: (attachment: AttachmentState) => void
  onRemove: (id: string) => void
}

/** The files a quote's document lists; download links are set outside the editor's preview. */
export interface QuoteViewAttachmentsContext {
  attachments: QuoteAttachment[]
  mode: 'preview' | 'detailed' | 'portal'
}

/** A tab of the quotes page, after Quotes. */
/** A tab of a section page modules contribute to (Analytics, Retention, Customers, Developers), each its own route. */
/** A saved segment rules can name: an audience, the customer list's `segment` filter. */
export interface CustomerSegment {
  id: string
  name: string
}

/** Where saved segments come from; without one, core offers no segment. */
export interface CustomerSegmentsSource {
  useSegments: () => CustomerSegment[]
}

export interface SectionTab {
  label: string
  /** Under the tenant, e.g. `intelligence/analytics/dashboards`; also the start of the paths the tab stays active on. */
  path: string
  /** Label of the tab it follows. */
  after?: string
  beta?: boolean
  /** Whether the tab shows; shown when unset. */
  useVisible?: () => boolean
  /** What waits on the caller there, shown beside the label when above zero. */
  useCount?: () => number | undefined
}

export interface QuoteListTab {
  label: string
  /** Under `quotes/`, e.g. `templates`; also the start of the paths the tab stays active on. */
  path: string
  /** Whether the tab shows; shown when unset. */
  useVisible?: () => boolean
}

export interface QuoteDetailContext {
  quote: DetailedQuote
  /** Reloads the quote after a change the slot made. */
  onChanged: () => void
}

export interface QuoteDetailNoticesContext extends QuoteDetailContext {
  /** Opens the discussion's composer, about a line of the quote when one is given. */
  onReply: (anchor?: string) => void
}

export interface QuoteDetailRailContext extends QuoteDetailContext {
  /** The line the composer is about, picked from the document; unset for the whole quote. */
  anchor?: string
  onAnchorChange: (anchor: string | undefined) => void
  /** Changes each time a line is picked or a reply is asked for: the composer takes the focus. */
  focusRequest: number
}

/** What the page shows of the discussion inside the document. */
export interface QuoteLineComments {
  useLineComments: (quote: DetailedQuote) => {
    /** Messages per line, keyed by the line's name. */
    countByLine: Record<string, number>
    /** Picking a line opens the composer about it. */
    canComment: boolean
  }
}

/** The portal signer confirming their email before a verified signature. */
export interface PortalQuoteSignatureCodeContext {
  email: string
  onVerified: () => void
  disabled?: boolean
}

export interface PortalAccountSettingsContext {
  control: Control<PortalAccountValues>
  /** The settings are not loaded yet. */
  disabled: boolean
}

/** The portal policy a subscription being created follows, and its changes over it. */
export interface SubscriptionPortalFieldContext {
  planId: string
  /** Unset: the plan's default, nothing changed; sent as `CreateSubscriptionRequest.portal`. */
  value?: MessageInitShape<typeof PortalAssignmentSchema>
  onChange: (value?: MessageInitShape<typeof PortalAssignmentSchema>) => void
}

/** The quote's Settings tab. */
export interface QuoteSettingsContext {
  quote: DetailedQuote
}

/** A column of the Wallets list, after Status. */
export interface WalletListColumn {
  id: string
  header: string
  Cell: ComponentType<{ wallet: WalletSummary }>
}

/** An entry of the Wallets list's status filter, after the core ones. */
export interface WalletListFilter {
  /** Its `?status=` value. */
  value: string
  label: string
  request: { status?: WalletStatus; autoTopUpFailing?: boolean }
}

/** A subscription of the portal, on its detail screen. */
export interface PortalSubscriptionContext {
  subscription: PortalSubscriptionDetails
  currency: string
}

/** A tab of the portal subscription screen, between Overview and Preview. */
export interface PortalSubscriptionTab {
  key: string
  label: string
  Tab: ComponentType<PortalSubscriptionContext>
}

/** The change-plan dialog of a portal subscription. */
export interface PortalChangePlanContext {
  subscriptionId: string
  onClose: () => void
  onApplied: () => void
}

/**
 * The plans the portal overview offers once the plan's limit is near: the section, rendered with
 * the id `UPGRADE_SECTION_ID`, or undefined while none is offered.
 */
export interface PortalUpgradeOffer {
  useSection: (ctx: { subscriptionId?: string; currency: string; enabled: boolean }) => ReactNode
}

/** Whether the portal Account settings may restrict what customers do; core only lifts restrictions. */
export interface PortalRestrictions {
  useAvailable: () => boolean
}

export interface PortalAlertsContext {
  credit?: GetCreditOverviewResponse
  /** Takes the customer to add credit to the wallet. */
  onAddCredit: (walletId: string) => void
}

export interface PortalBalanceContext {
  credit: GetCreditOverviewResponse
}

export interface PortalBalanceWalletContext extends PortalBalanceContext {
  wallet: PortalWallet
  /** A card of its own below the add-credit card shown while usage is paused; else inside the
   * wallet's balance card, after its Add credit button. */
  standalone: boolean
}

export interface FinanceExportsContext {
  /** The page's group the slot renders in; a module renders its rows in their own group only. */
  group: 'billing' | 'accounting' | 'tax' | 'warehouse'
  invoicingEntityId: string
  /** The entity's ISO country code. */
  country: string
  /** The page's period, first and last month included, as `YYYY-MM`. */
  from: string
  to: string
}

export interface CustomerParentContext {
  customerId: string
  /** The current parent, if any. */
  parentId?: string
}

/** A grant's fields in the Add credit dialog that narrow what the credit pays for. */
export interface AddCreditScopeContext {
  control: Control<AddCreditValues>
  /** The wallet holds a credit unit, not money. */
  creditUnit: boolean
  subscriptions: { id: string; planName: string; startDate: string; scopeLabel?: string }[]
  allowedProductIds?: ReadonlySet<string>
  allowedHint?: string
}

/** The Customer emails settings tab as core renders it, for a slot rendering it in its place. */
export interface CustomerEmailsTabContext {
  defaultTab: ReactNode
}

/** What a customer-facing page shows by default in an attribution slot. */
export interface AttributionContext {
  attribution: ReactNode
}

/**
 * Slots filled with components, keyed to the props each component receives. Named
 * `<screen>.<area>`; contributions render in module order at the place documented below.
 */
export interface ComponentSlots {
  /** Over the top of the tenant pages, above the tenant status banner. */
  'layout.banners': Record<never, never>
  /** Below the sidebar's tenant picker, above the main navigation; not in Express organizations. */
  'layout.sidebarActions': Record<never, never>
  /** In Home's Overview, under the MRR card: the edition's own card (this month's target). */
  'home.rangeAside': Record<never, never>
  /** Above the rows of the invoice and subscription lists; without one, no chart toggle. */
  'listPage.metricStrip': ListMetricStripContext
  /** On the Margin page's Overview, above the figures: e.g. usage no cost prices. */
  'margin.panels': Record<never, never>
  /** In Settings › Unit economics, before the cost cards: a module's own view of some of them. */
  'margin.costs': Record<never, never>
  /** Finance › Exports, in each of its groups after the core files: a module's own, as `ExportRow`s. */
  'finance.exports': FinanceExportsContext
  /** Account settings fields of the customer creation form, after the currency. */
  'customerCreate.fields': CustomerCreateFieldsContext
  /** At the top of the customer's overview tab. */
  'customerDetail.attention': CustomerDetailContext
  /** On the customer's Usage & revenue tab, after the usage. */
  'customerUsage.sections': CustomerDetailContext
  /** On the customer's Entitlements tab, after the overrides. */
  'customerEntitlements.sections': CustomerDetailContext
  /** Above the subscription, after the core notices. */
  'subscriptionDetail.attention': SubscriptionDetailContext
  /** Under the next invoice's title: what is billed before it, such as a phase's adjustment. */
  'subscriptionDetail.nextInvoiceNotice': NextInvoiceNoticeContext
  /** At the end of the subscription's main column, after the core sections. */
  'subscriptionDetail.sections': SubscriptionDetailContext
  /** Under the subscription's pricing: its contract over time. */
  'subscriptionDetail.overview': SubscriptionDetailContext
  /** In the subscription's sidebar, after its term; each renders its own sections. */
  'subscriptionDetail.sidebar': SubscriptionDetailContext
  /** Inside the subscription's Term section, after its dates: its contract term. */
  'subscriptionDetail.termRows': SubscriptionDetailContext
  /** Inside the subscription's Billing section, after its rows: e.g. its portal policy. */
  'subscriptionDetail.billingRows': SubscriptionDetailContext
  /** Right under a draft version's prices: how they change over a subscription's life. */
  'planDetail.pricing': PlanVersionContext
  /**
   * Above a version's prices: its phases, one picked (`?phase=<offset months>`) for the prices to
   * show; a draft's list prices without one picked.
   */
  'planDetail.phases': PlanVersionContext
  /** At the end of the plan page, after the core sections and above the version footer. */
  'planDetail.sections': PlanVersionContext
  /** The annexes section of the draft invoice form, after the discount. */
  'invoiceEdit.annexes': InvoiceEditAnnexesContext
  /** The dialog creating another invoicing entity; without one, the entity picker offers no creation. */
  'invoicingEntitySelect.createDialog': InvoicingEntityCreateContext
  /** Rows of the General settings form, after the customer emails row. */
  'generalSettings.rows': GeneralSettingsContext
  /** Rows of the Invoices settings form, before the billing-information row; each saves on its own. */
  'invoiceSettings.rows': InvoiceSettingsContext
  /** In place of the Customer emails settings tab, which it receives; the first one is used. */
  'customerEmailsSettings.tab': CustomerEmailsTabContext
  /** In the Add credit dialog's advanced grant fields, before the priority. */
  'addCredit.scopeFields': AddCreditScopeContext
  /** Rows of the customer email Sender settings' "Branding in emails" group, after the footer. */
  'emailSenderSettings.brandingRows': Record<never, never>
  /** After the customer's parent on its overview; without one, the parent is read-only. */
  'customerDetail.parentActions': CustomerParentContext
  /** Rows of the customer's Details, after its identifiers and tax. */
  'customerDetail.detailRows': CustomerDetailContext
  /** Rows of the customer's Invoicing details, after the invoicing emails. */
  'customerDetail.invoicingRows': CustomerDetailContext
  /** Below the payments of an invoice that is not a draft. */
  'invoiceDetail.sections': InvoiceDetailContext
  /** Sections of the Branding settings form, after the core sections. */
  'brandingSettings.sections': Record<never, never>
  /** Sections of the Customer portal settings, before its Account section. */
  'portalSettings.sections': Record<never, never>
  /** In place of the customer portal's footer attribution, which it receives. */
  'portalApp.attribution': AttributionContext
  /** In place of the attribution under each embedded portal widget, which it receives. */
  'portalEmbed.attribution': AttributionContext
  /** In place of the quote page's attribution, which it receives. */
  'quotePortal.attribution': AttributionContext
  /** In place of the attribution in the payment panel's footer, which it receives. */
  'paymentPanel.attribution': AttributionContext
  /** Sections of the Security page's two-factor tab, after the member's own settings. */
  'securitySettings.policies': Record<never, never>
  /** Next to the status badge of each wallet's card on the customer's Credit tab. */
  'customerWallet.badges': WalletContext
  /** Beside the period's usage on each wallet's card on the customer's Credit tab. */
  'customerWallet.sections': CustomerWalletCardContext
  /** The wallet settings dialog; the first one replaces the core one, which edits a credit unit wallet's agreed price. */
  'wallet.settingsDialog': WalletSettingsDialogContext
  /** Among the subscription's notices, after the errored one; each renders `Band`s. */
  'subscriptionDetail.notices': SubscriptionNoticesContext
  /** In the subscription's Cancel dialog, after the timing: its contract; the first one is used. */
  'subscriptionCancel.contract': SubscriptionCancelContext
  /** In the header of the subscription's Usage limits section. */
  'subscriptionDetail.usageLimitsAside': SubscriptionDetailContext
  /** In the Status column of the Wallets list, after the wallet's status. */
  'walletList.statusBadges': { wallet: WalletSummary }
  'eventDetail.actions': EventDetailActionsContext
  /** The breakdown key field of the metric create and edit forms; without one, the metric detail still shows a stored key. */
  'metricForm.usageBreakdownKey': MetricBreakdownKeyContext
  /** At the top of the new metric form (not a duplicate): metrics a module sets up with their cards. */
  'metricCreate.templates': MetricTemplatesContext
  /** In the new rate card dialog, above its fields (not when saving a price's rates): cards a module sets up. */
  'rateCardCreate.templates': RateCardTemplatesContext
  /** On a rate card's sheet, in its Rates tab above the table: a module's section of the card. */
  'rateCardSheet.sections': RateCardSheetContext
  /** The "When credit runs out" field of a draft plan version; without one, the stored rule is shown read-only. */
  'planEdit.creditRule': PlanCreditRuleContext
  /** The plan version's minimum, in its Contract terms; without one, a stored minimum shows read-only. */
  'planDetail.minimumCommitment': PlanMinimumCommitmentContext
  /** The Offers page's editor of a catalog offer; the first one is used. Without one, offers are read only. */
  'offers.editor': OfferEditorContext
  /** In the plan's Start offer form, after its grants and before its actions; without one, eligibility shows read-only. */
  'planDetail.trial': PlanTrialContext
  /** The subscription creation's Schedule section; without one, the subscription takes the plan's phase template. */
  'subscriptionCreate.schedule': SubscriptionScheduleFieldContext
  /** In the subscription creation's Contract terms; without one, the subscription takes the plan's default term. */
  'subscriptionCreate.term': SubscriptionTermFieldContext
  /** In the subscription creation's Billing configuration, after Payment; without one, the subscription follows its plan's portal policy. */
  'subscriptionCreate.portal': SubscriptionPortalFieldContext
  /** The Contract terms of the subscription creation; without one, the subscription takes the plan's minimum. */
  'subscriptionCreate.minimumCommitment': MinimumCommitmentFieldContext
  /** The Contract terms of the quote form; without one, an edited quote keeps its minimum and a new one takes the plan's. */
  'quoteCreate.minimumCommitment': MinimumCommitmentFieldContext
  /** In the Document section of the quote form, after the sections; without one, an edited quote keeps its files. */
  'quoteCreate.attachments': QuoteAttachmentsFieldContext
  /** In the quote editor's pricing, under its lines: the prices that change later; not in a template. */
  'quoteCreate.priceSchedule': QuotePhasesFieldContext
  /** In the quote editor's subscription terms, after the end; not in a template. */
  'quoteCreate.term': QuoteTermFieldContext
  /** After the quote's terms: the volume agreement it joins; not in a template. */
  'quoteCreate.volumeAgreement': QuoteVolumeAgreementContext
  /** In the quote's document, before the signatures: the files signed with it. */
  'quoteView.attachments': QuoteViewAttachmentsContext
  /** Header of the quote form: starting from a template, saving the quote as one. */
  'quoteCreate.templates': QuoteTemplatesContext
  /** On the quote page, above the tabs: approvals, the customer's change requests. */
  'quoteDetail.notices': QuoteDetailNoticesContext
  /** On the quote page's side rail, after the signers: the discussion. */
  'quoteDetail.rail': QuoteDetailRailContext
  /**
   * The primary action of a draft quote that needs an approval it does not have yet; the first
   * one is used. Without one, sending stays disabled.
   */
  'quoteDetail.approvalAction': QuoteDetailContext
  /** In the Customer portal section of the quote's Settings tab, after the recipient's actions. */
  'quoteSettings.portal': QuoteSettingsContext
  /** In the signers card of an accepted quote, after the signed PDF: the certificate's details. */
  'quoteDetail.certificate': QuoteDetailContext
  /** In the Subscriptions list header, before Import CSV. */
  'subscriptionList.actions': Record<never, never>
  /** In the Plans list header, before New plan; for members managing the catalog. */
  'plans.listActions': Record<never, never>
  /** The Storefront's sections after "Plans on offer": how customers sign up, and each plan's portal
   * policy. The first one is used; without one, the core shows them as available with the customer portal. */
  'storefront.sections': StorefrontContext
  /** The Storefront preview's Portal tab: what a customer can change to. The first one is used. */
  'storefront.portalPreview': StorefrontContext
  /** Marks beside an offered plan's name, e.g. the sign-up plan. */
  'storefront.planTags': StorefrontPlanContext
  /** Above the quote list: pending approvals. */
  'quoteList.aside': Record<never, never>
  /** In the quote list header, before New Quote. */
  'quoteList.actions': Record<never, never>
  /** Replaces the quote list's New Quote button, e.g. with one that also starts from a template. */
  'quoteList.newQuote': Record<never, never>
  /** Rows of the portal Account settings' Credit group, after Top up credit; bound to the core form and saved with it. */
  'portalAccountSettings.rows': PortalAccountSettingsContext
  /** Portal banners, before the hard-limit one. */
  'portal.alerts': PortalAlertsContext
  /** At the end of the portal overview, after the recent invoices. */
  'portal.overview.sections': Record<never, never>
  /**
   * The code a verified signature's signer confirms before signing; the first one is used.
   * Without one, such a quote cannot be signed from the portal.
   */
  'portal.quoteSignatureCode': PortalQuoteSignatureCodeContext
  /** On each wallet of the portal Credit page. */
  'portal.balance.wallet': PortalBalanceWalletContext
  /** Once on the portal Credit page, after the wallets: the dialogs a module opens. */
  'portal.balance.dialogs': PortalBalanceContext
  /** The cancel dialog of a portal subscription; the first one replaces the core confirmation. */
  'portal.subscription.cancelFlow': PortalCancelFlowContext
  /** In the portal subscription's header, before Cancel. */
  'portal.subscription.actions': PortalSubscriptionContext
  /** At the end of the portal subscription's Overview tab. */
  'portal.subscription.sections': PortalSubscriptionContext
  /** The dialog the portal's change-plan entries open; the first one is used. */
  'portal.changePlan': PortalChangePlanContext
  /** On the portal Credit page, after the credit cards. */
  'portal.balance.redeem': Record<never, never>
  /** In the Storefront's "In the portal" section, under the plans: how cancelling works. */
  'journey.cancellation': Record<never, never>
}

/** A row of Home's Needs attention, shown when its count is above zero. */
export interface HomeAttentionRow {
  id: string
  group: 'money' | 'blocked' | 'approvals' | 'customers'
  tone: 'critical' | 'warning' | 'info'
  label: string
  count: number
  /** What the row shows on its right: an amount (Money), else the count. */
  value?: string
  /** One short line under it. */
  detail?: string
  /** Relative to the tenant's base path. */
  href: string
}

/** Rows a module adds to Home's Needs attention; `undefined` while loading. */
export interface HomeAttentionSource {
  id: string
  useRows: () => HomeAttentionRow[] | undefined
}

/** Every slot, keyed to the item a module contributes; component slots take the component. */
/** A sandbox template an edition adds to the new-tenant form, by the code the API takes. */
export interface SandboxTemplateOption {
  code: string
  label: string
  useVisible: () => boolean
  /** What the edition seeds for the default example: names it, in place of core's. */
  isDefault?: boolean
}

export type Slots = {
  /** Sections of the sidebar's main navigation, each after the core entry it names. */
  'layout.navMain': NavMainSection
  /** Pictures and short videos of our catalog's products, in the order shown. */
  'locked.productMedia': ProductMedia
  /** Where "Request a trial" sends its request; the first available one is used. */
  'locked.requestChannel': OwnFeatureRequestChannel
  /** The products of our catalog the modules own, one entry per product code. */
  products: ProductEntry
  /** Entries of the sidebar footer, after the core entries. */
  'layout.navSecondary': NavSecondaryItem
  /** Tabs of the settings page, placed in their section. */
  'settings.tabs': SettingsTab
  /** Tabs of the Security settings page, sorted with the core tabs by `order`. */
  'securitySettings.tabs': SettingsSubTab
  /** Tabs of the Accounting settings page, which shows once one of them is visible. */
  'accountingSettings.tabs': SettingsSubTab
  /** Columns of the customer list, after the name. */
  'customerList.columns': CustomerListColumn
  /** Tabs of the customer page, placed among the core tabs. */
  'customerDetail.tabs': DetailTab<CustomerDetailContext>
  /** Tabs of the quote page, placed among Document, Revisions, Audit trail and Settings. */
  'quoteDetail.tabs': DetailTab<QuoteDetailContext>
  /** Comment counts on the document's lines; the first one is used. */
  'quoteDetail.lineComments': QuoteLineComments
  /** Tabs of the quotes page, after Quotes; without one, the page has no tabs. */
  'quoteList.tabs': QuoteListTab
  /** Tabs of the Offers page, after Offers and Coupons. */
  'offers.tabs': OffersTab
  /** Tabs of the Analytics pages (Intelligence › Analytics). */
  'analytics.tabs': SectionTab
  /** Tabs of the Retention pages (Billing › Retention). */
  'retention.tabs': SectionTab
  /** Tabs of the Customers pages, after Customers and Wallets. */
  'customers.tabs': SectionTab
  /** The saved segments the customer filters and audiences offer; the first one is used. */
  'customers.segments': CustomerSegmentsSource
  /** Tabs of the Metrics pages, after Metrics. */
  'metrics.tabs': SectionTab
  /** Tabs of the Developers pages, after Events, Webhooks and API keys. */
  'developers.tabs': SectionTab
  /** Entries of the subscription's action menu, after Edit Billing Settings. */
  'subscriptionDetail.actions': DetailAction<SubscriptionDetailContext>
  /** The subscription's phases, read by the core page; the first one is used. */
  'subscriptionDetail.phases': SubscriptionPhaseHooks
  /** A plan version's default term; the first one is used. */
  'plans.defaultTerm': PlanTermSource
  'subscriptionDetail.toldEvents': SubscriptionToldEvents
  'eventList.selectionActions': EventSelectionAction
  /** Notices of the help page, picked by `?topic=<id>`. */
  'help.topics': HelpTopic
  'customerEmails.schedules': CustomerEmailSchedule
  /** Email kinds a module sends: the Emails view lists them only then. */
  'customerEmails.kinds': EmailKind
  /** Queries refreshed with the wallet queries whenever credit changes. */
  'wallets.queries': DescMethodUnary
  /** Queries refreshed with the portal's after any portal action. */
  'portal.queries': DescMethodUnary
  /** Queries left stale after any portal action, not refetched: previews of the change just made. */
  'portal.previews': DescMethodUnary
  /** Tabs of the portal subscription screen, after Overview. */
  'portal.subscription.tabs': PortalSubscriptionTab
  /** Plans offered on the portal overview when the plan's limit is near; the first one is used. */
  'portal.upgrade': PortalUpgradeOffer
  /** Restrictions of the portal Account settings; without one, a row shows only to lift its own. */
  'portalAccountSettings.restrictions': PortalRestrictions
  /** The live view of each wallet on the customer's Credit tab; the first one is used, without one the ledger figures show. */
  'customerWallet.live': CustomerWalletLive
  /** The live credit of a subscription; the first one replaces the core rows. */
  'subscriptionCredit.live': SubscriptionCreditLive
  /** Columns of the Wallets list, after Status. */
  'walletList.columns': WalletListColumn
  /** Entries of the Wallets list's status filter, after the core ones. */
  'walletList.filters': WalletListFilter
  /** Rollouts from the plan's actions; the first one is used, without one there are none. */
  'planDetail.rollouts': PlanRollouts
  /** A tab beside Subscriptions and Renewals; the first one is used, without one there is none. */
  'subscriptionList.tab': SubscriptionListTab
  /** Cards of the plan's "More for this plan", after the core ones. */
  'planDetail.extras': PlanDetailExtra
  /** The first phase's prices in the plan's first invoice; the first one is used, without one the list prices. */
  'planDetail.startPrices': PlanStartPricesSource
  /** Catalog offers in the subscription creation's discount menu; the first one is used, without one the plan's offer or none. */
  'subscriptionCreate.offer': StartOfferCatalog
  /** Catalog offers in the quote editor's discount menu; the first one is used, without one the plan's offer or none. */
  'quoteCreate.offer': StartOfferCatalog
  /** Campaigns a purchase link's UTM builder suggests; the first one is used. */
  'purchaseLinks.campaigns': CampaignSuggestions
  /** Rows of Home's Needs attention, after the core rows of each group. */
  'home.attention': HomeAttentionSource
  /**
   * Notes on the rows of a rate card's rates table: a status, asides, a group, filters and menu
   * entries. Without one, the table shows its rates alone.
   */
  'rateCardSheet.rows': RateCardRowsSource
  /** Example data a new sandbox can be filled with, after the core examples. */
  'tenantCreate.sandboxTemplates': SandboxTemplateOption
} & { [K in keyof ComponentSlots]: ComponentType<ComponentSlots[K]> }

export interface WebModule {
  id: string
  /** Top-level routes, outside the session guard. */
  rootRoutes?: RouteObject[]
  /** Children of the protected `/` route (signed-in user, no organization in the path). */
  protectedRoutes?: RouteObject[]
  /** Children of the `/:organizationSlug` route. */
  orgRoutes?: RouteObject[]
  /** Children of the `:tenantSlug` route. */
  tenantRoutes?: RouteObject[]
  /** Public customer-portal routes, outside the session guard. */
  portalRoutes?: RouteObject[]
  slots?: { [K in keyof Slots]?: Slots[K][] }
}

export interface Edition {
  id: string
  modules: WebModule[]
}

export const defineModule = (module: WebModule): WebModule => module
export const defineEdition = (edition: Edition): Edition => edition
