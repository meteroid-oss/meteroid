import { Briefcase, SquareTerminal } from 'lucide-react'

import {
  BillingIcon,
  CatalogIcon,
  CustomersIcon,
  HomeIcon,
  SettingsIcon,
  SupportIcon,
} from '@/components/icons/AppIcons'
import { editionId, placeAfter } from '@/edition'
import { env } from '@/lib/env'

import type { NavMainItem, NavMainSectionState, NavSecondaryItem } from '@/edition/types'

// Read permission a top-level nav section requires. Sections without an entry
// (Home) are always shown. Sub-items inherit their parent's permission unless
// listed in NAV_SUB_READ_PERMISSION. Mirrors the backend RBAC classification.
const NAV_READ_PERMISSION: Record<string, string> = {
  Catalog: 'catalog:read',
  Customers: 'customers:read',
}

// Billing spans several permissions, so its sub-items are gated individually and
// the section shows while at least one remains.
const NAV_SUB_READ_PERMISSION: Record<string, string> = {
  Subscriptions: 'billing:subscriptions:read',
  Invoices: 'billing:invoices:read',
  Quotes: 'billing:quotes:read',
  Accounts: 'alerts:read',
}

type NavSubItem = Omit<NavMainItem, 'permission'> & { disabled?: boolean; count?: number }

/** The tabs of Developers the caller sees, in order (see DeveloperTabs), when none is passed. */
export const CORE_DEVELOPER_PATHS = ['events', 'developers/webhooks', 'developers/api-keys']

// One entry for every page of Developers: it opens the first tab the caller may see, stays
// selected on the others, and leaves when there is none.
const developersEntry = (paths: string[]) =>
  paths.length === 0
    ? []
    : [
        {
          title: 'Developers',
          url: paths[0],
          icon: SquareTerminal,
          also: [...paths.slice(1), 'developers'],
        },
      ]

// The open-source edition lists what Meteroid Enterprise adds on one page, linked last in the nav.
const enterpriseNav = () =>
  editionId() === 'oss' ? [{ title: 'Enterprise', url: 'settings/enterprise', icon: Briefcase }] : []

export const getFilteredSidebarItems = (
  isExpress: boolean,
  canView: (permission: string) => boolean = () => true,
  moduleNavSecondary: NavSecondaryItem[] = [],
  moduleNavMain: NavMainSectionState[] = [],
  developerPaths: string[] = CORE_DEVELOPER_PATHS
) => {
  const byPermission = (item: { title: string }) => {
    const required = NAV_READ_PERMISSION[item.title]
    return !required || canView(required)
  }
  const bySubPermission = (item: { title: string }) => {
    const required = NAV_SUB_READ_PERMISSION[item.title]
    return !required || canView(required)
  }
  if (!isExpress) {
    const byItemPermission = (item: NavMainItem) =>
      !item.permission || [item.permission].flat().some(canView)
    const moduleItems = (section: NavMainSectionState) =>
      section.items.filter(byItemPermission).map(({ permission: _, ...sub }) => ({
        ...sub,
        count: section.counts[sub.title],
      }))
    // A section with locked features ends on "More", its overview; with no open entry left, the
    // section is that one link.
    const moduleSection = (section: NavMainSectionState) => {
      const items = moduleItems(section)
      const head = { title: section.title, icon: section.icon, new: section.new }
      if (!section.overview || !section.locked) return { ...head, items }
      const also = section.closedUrls ?? []
      if (items.length === 0) return { ...head, url: section.overview, also }
      return { ...head, items: [...items, { title: 'More', url: section.overview, also }] }
    }
    // The sections placed after a core entry, then those after each of them.
    const sectionsAfter = (title: string, placed: Set<string>): NavMainSectionState[] =>
      moduleNavMain
        .filter(
          section =>
            section.after === title && !coreFolders.has(section.title) && !placed.has(section.title)
        )
        .flatMap(section => {
          placed.add(section.title)
          return [section, ...sectionsAfter(section.title, placed)]
        })
    const coreFolders = new Set(
      sidebarItems.mainNav.filter(item => 'items' in item && item.items).map(item => item.title)
    )
    // A module section titled like a core folder adds its entries to the folder.
    const coreNav = [...sidebarItems.mainNav, ...developersEntry(developerPaths)]
      .filter(byPermission)
      .map(item =>
        'items' in item && item.items
          ? {
              ...item,
              items: placeAfter<NavSubItem>(
                item.items.filter(bySubPermission),
                moduleNavMain.filter(section => section.title === item.title).flatMap(moduleItems),
                sub => sub.title
              ).map(({ after: _, ...sub }) => sub),
            }
          : item
      )
    const placedSections = new Set<string>()
    const mainNav = coreNav
      .flatMap(item => [item, ...sectionsAfter(item.title, placedSections).map(moduleSection)])
      // A section whose sub-items are all gated out has nothing to open.
      .filter(item => !('items' in item && item.items) || item.items.length > 0)
    return {
      ...sidebarItems,
      mainNav,
      navSecondary: [
        ...sidebarItems.navSecondary,
        ...moduleNavSecondary.map(({ title, url, icon }) => ({ title, url, icon })),
      ],
      navTrailing: enterpriseNav(),
    }
  }

  return {
    mainNav: [
      {
        title: 'Home',
        url: '.',
        icon: HomeIcon,
      },
      {
        title: 'Customers',
        url: 'customers',
        icon: CustomersIcon,
      },
      {
        title: 'Catalog',
        icon: CatalogIcon,
        items: [
          {
            title: 'Plans',
            url: 'plans',
          },
          {
            title: 'Metrics',
            url: 'metrics',
          },
        ],
      },
      {
        title: 'Billing',
        icon: BillingIcon,
        items: [
          {
            title: 'Subscriptions',
            url: 'subscriptions',
          },
          {
            title: 'Invoices',
            url: 'invoices',
          },
        ],
      },
      ...developersEntry(developerPaths),
    ],
    navSecondary: [
      {
        title: 'Settings',
        url: 'settings',
        icon: SettingsIcon,
      },
      {
        title: 'Help & Feedback',
        url: 'help',
        icon: SupportIcon,
      },
    ],
    navTrailing: enterpriseNav(),
  }
}

export const sidebarItems = {
  mainNav: [
    {
      title: 'Home',
      url: '.',
      icon: HomeIcon,
    },
    {
      title: 'Customers',
      url: 'customers',
      icon: CustomersIcon,
      // The tenant's wallets are a tab of Customers.
      also: ['wallets'],
    },
    {
      title: 'Billing',
      icon: BillingIcon,
      items: [
        {
          title: 'Subscriptions',
          url: 'subscriptions',
        },
        {
          title: 'Invoices',
          url: 'invoices',
          // Credit notes are a tab of Invoices.
          also: ['credit-notes'],
        },
        {
          title: 'Quotes',
          url: 'quotes',
        },
      ],
    },

    {
      title: 'Catalog',
      icon: CatalogIcon,
      items: [
        {
          title: 'Plans',
          url: 'plans',
        },
        {
          title: 'Products',
          url: 'items',
        },
        {
          title: 'Metrics',
          url: 'metrics',
        },
        {
          title: 'Offers',
          url: 'offers',
        },
        {
          title: 'Add-ons',
          url: 'addons',
        },
        {
          title: 'Features',
          url: 'features',
          disabled: !env.entitlementsEnabled,
        },
      ],
    },
  ],
  navSecondary: [
    {
      title: 'Settings',
      url: 'settings',
      icon: SettingsIcon,
    },
    {
      title: 'Help & Feedback',
      url: 'help',
      icon: SupportIcon,
    },
  ],
}
