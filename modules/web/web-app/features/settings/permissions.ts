// Display metadata for the RBAC permission vocabulary. The codes and grouping
// are owned by the backend (`common_domain::rbac`); this only makes them
// human-readable. Unknown codes fall back to a title-cased label so a new
// backend permission still renders before this map is updated.

export const PERMISSION_GROUP_LABELS: Record<string, string> = {
  customers: 'Customers',
  billing: 'Billing',
  catalog: 'Product catalog',
  analytics: 'Analytics',
  events: 'Usage events',
  // The codes predate the Signals name and stay `alerts:*`, as roles store them.
  alerts: 'Signals',
  targets: 'Targets',
  accounting: 'Accounting',
  policies: 'Policies',
  developers: 'Developers',
  settings: 'Settings',
  members: 'Members',
  roles: 'Roles',
  organization: 'Organization',
}

// Order groups from day-to-day operations down to governance.
export const PERMISSION_GROUP_ORDER = [
  'customers',
  'billing',
  'catalog',
  'analytics',
  'events',
  'alerts',
  'targets',
  'accounting',
  'policies',
  'developers',
  'settings',
  'members',
  'roles',
  'organization',
]

export const PERMISSION_LABELS: Record<string, { label: string; description?: string }> = {
  'customers:read': {
    label: 'View customers',
    description: 'Customers, their details and usage',
  },
  'customers:manage': {
    label: 'Manage customers',
    description: 'Create, edit and archive customers; assign owners and connections',
  },
  'billing:subscriptions:read': {
    label: 'View subscriptions',
    description: 'Subscriptions, trials, renewals and retention',
  },
  'billing:subscriptions:manage': {
    label: 'Manage subscriptions',
    description: 'Create, change, pause and cancel subscriptions; apply offers and coupons',
  },
  'billing:invoices:read': {
    label: 'View invoices',
    description: 'Invoices, credit notes, payments, customer credit, sent emails and reminders',
  },
  'billing:invoices:manage': {
    label: 'Manage invoices',
    description: 'Create, edit, finalize and void invoices and credit notes',
  },
  'billing:invoices:send': {
    label: 'Send invoices',
    description: 'Resend invoice emails and payment links; send, pause or resume reminders',
  },
  'billing:payments:manage': {
    label: 'Manage payments',
    description: "Record payments and refunds, mark invoices paid, and adjust a customer's credit",
  },
  'billing:quotes:read': {
    label: 'View quotes',
    description: 'Quotes, their documents and approvals',
  },
  'billing:quotes:manage': {
    label: 'Manage quotes',
    description: 'Create, send and expire quotes; request and decide approvals',
  },
  'billing:settings:read': {
    label: 'View billing settings',
    description: 'Merchant, branding, invoices, taxes, payment methods and credit settings',
  },
  'billing:settings:manage': {
    label: 'Manage billing settings',
    description: 'Edit invoicing entities, bank accounts, taxes, payment methods and credit units',
  },
  'catalog:read': {
    label: 'View catalog',
    description: 'Plans, products, metrics, offers, add-ons, coupons and features',
  },
  'catalog:manage': {
    label: 'Manage catalog',
    description: 'Create and edit plans, prices, products, metrics, offers and features',
  },
  'analytics:read': {
    label: 'View analytics',
    description: 'Home figures, analytics, segments, customer activity and the Pricing Lab',
  },
  'analytics:sql': {
    label: 'Run SQL',
    description: 'Query all billing data (customers, invoices, payments, usage) and manage saved queries',
  },
  'events:read': {
    label: 'View usage events',
    description: 'Developers › Events and Billing › Usage',
  },
  'alerts:read': { label: 'View signals', description: 'Signals and monitors' },
  'alerts:manage': {
    label: 'Manage signals',
    description: 'Create, mute and dismiss signals and monitors',
  },
  'targets:read': { label: 'View targets', description: 'Targets, the plan and its history' },
  'targets:manage': { label: 'Manage targets', description: 'Set and change targets and the plan' },
  'accounting:read': {
    label: 'View the books',
    description: 'Revenue recognition, journals, exports and tax reports',
  },
  'accounting:manage': {
    label: 'Manage the books',
    description: 'Close months, approve manual entries, edit the chart and posting settings',
  },
  'policies:read': {
    label: 'View policies',
    description: 'Payment reminders, renewal notices, quote approval rules and activation milestones',
  },
  'policies:manage': {
    label: 'Manage policies',
    description: 'Edit payment reminders, retries, renewal notices, approval rules and milestones',
  },
  'developers:read': {
    label: 'View developer settings',
    description: 'API keys, webhooks, integrations, data pipeline and batch jobs',
  },
  'developers:manage': {
    label: 'Manage developer settings',
    description: 'API keys and webhook secrets, integrations, workflows, imports and event corrections',
  },
  'settings:read': {
    label: 'View settings',
    description: 'General, customer emails, notifications and custom properties',
  },
  'settings:manage': {
    label: 'Manage settings',
    description: 'Edit the workspace, customer emails, notification channels and custom properties',
  },
  'members:manage': { label: 'Manage members', description: 'Invite, remove and assign roles to members' },
  'roles:manage': { label: 'Manage roles', description: 'Create, edit and delete custom roles' },
  'organization:manage': {
    label: 'Manage organization',
    description: 'Organization settings, two-factor policy, SSO, security and audit logs',
  },
}

const titleCase = (value: string) =>
  value.charAt(0).toUpperCase() + value.slice(1).replace(/[:_]/g, ' ')

// `x:manage` grants `x:read` (mirrors the backend `RolePermissions::contains`
// implication). Returns the manage code that implies this read, or null.
export const impliedByManage = (code: string): string | null =>
  code.endsWith(':read') ? `${code.slice(0, -':read'.length)}:manage` : null

// Other grants implying a code: sending invoices implies reading them (backend `is_implied_by`).
const IMPLIED_BY: Record<string, string[]> = {
  'billing:invoices:read': ['billing:invoices:send'],
}

/** The codes that each grant `code`, its manage counterpart first. */
export const impliedBy = (code: string): string[] => {
  const manage = impliedByManage(code)
  return [...(manage ? [manage] : []), ...(IMPLIED_BY[code] ?? [])]
}

/** Whether the held codes grant `code`, directly or by implication. */
export const grants = (held: readonly string[], code: string): boolean =>
  held.includes(code) || impliedBy(code).some(other => held.includes(other))

export const permissionLabel = (code: string): string => PERMISSION_LABELS[code]?.label ?? titleCase(code)

export const permissionDescription = (code: string): string | undefined =>
  PERMISSION_LABELS[code]?.description

export const groupLabel = (group: string): string => PERMISSION_GROUP_LABELS[group] ?? titleCase(group)

export interface PermissionGroup {
  group: string
  label: string
  codes: string[]
}

/**
 * Bucket permission codes by their `group`, ordered by {@link PERMISSION_GROUP_ORDER}
 * with any unknown group appended alphabetically.
 */
export const groupPermissions = (permissions: { code: string; group: string }[]): PermissionGroup[] => {
  const byGroup = new Map<string, string[]>()
  for (const p of permissions) {
    const codes = byGroup.get(p.group) ?? []
    codes.push(p.code)
    byGroup.set(p.group, codes)
  }
  return [...byGroup.keys()]
    .sort((a, b) => {
      const ia = PERMISSION_GROUP_ORDER.indexOf(a)
      const ib = PERMISSION_GROUP_ORDER.indexOf(b)
      return (ia === -1 ? Infinity : ia) - (ib === -1 ? Infinity : ib) || a.localeCompare(b)
    })
    .map(group => ({ group, label: groupLabel(group), codes: byGroup.get(group) ?? [] }))
}

export interface RoleTemplate {
  name: string
  /** The codes it grants; `reads` adds every read the server lists. */
  codes: string[]
  reads?: boolean
}

// Presets of the "New role" editor: they fill its checkboxes, adjusted before saving.
export const ROLE_TEMPLATES: RoleTemplate[] = [
  {
    name: 'Finance',
    codes: [
      'customers:read',
      'billing:subscriptions:read',
      'billing:invoices:manage',
      'billing:payments:manage',
      'billing:invoices:send',
      'billing:settings:manage',
      'accounting:manage',
      'analytics:read',
    ],
  },
  {
    name: 'Support',
    codes: [
      'customers:read',
      'billing:subscriptions:read',
      'billing:invoices:read',
      'billing:invoices:send',
      'billing:quotes:read',
      'catalog:read',
      'events:read',
    ],
  },
  {
    name: 'Developer',
    codes: ['developers:manage', 'events:read', 'catalog:read', 'customers:read'],
  },
  { name: 'Read-only', codes: [], reads: true },
]

/** The template's codes among those the server lists. */
export const roleTemplateCodes = (template: RoleTemplate, available: readonly string[]): string[] =>
  available.filter(
    code => template.codes.includes(code) || (template.reads === true && code.endsWith(':read'))
  )
