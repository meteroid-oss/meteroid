import { timestampDate } from '@bufbuild/protobuf/wkt'

import { productSections } from '@/features/entitlements/productGroups'
import { LimitOrigin } from '@/rpc/portal/customer/v1/models_pb'

import { clampPct, decimalStr } from './format'
import { boundaryDay, boundaryMonth } from './walletFormat'

import type {
  CreditLimitStatus,
  LimitGroupUsage,
  UsageLimitStatus,
} from '@/rpc/portal/customer/v1/models_pb'

type Window = 'Daily' | 'Weekly' | 'Monthly' | 'Yearly'

const DAY_MS = 86_400_000

export const limitWindow = (limit: UsageLimitStatus): Window | undefined => {
  if (!limit.windowStart || !limit.resetsAt) return undefined
  const days = Math.round(
    (timestampDate(limit.resetsAt).getTime() - timestampDate(limit.windowStart).getTime()) / DAY_MS
  )
  if (days === 1) return 'Daily'
  if (days === 7) return 'Weekly'
  if (days >= 28 && days <= 31) return 'Monthly'
  if (days === 365 || days === 366) return 'Yearly'
  return undefined
}

/** The limit counted by this plan, e.g. the Free plan's token cap. */
export const planLimitOf = (limits: UsageLimitStatus[]) =>
  limits.find(limit => limit.origin === LimitOrigin.PLAN && limit.hard)

const ACRONYMS = new Set(['api', 'id', 'ip', 'url', 'sdk'])

/** The limits by product when they span several; one group without a heading else. */
export const limitSections = (
  limits: UsageLimitStatus[]
): { key: string; heading?: string; limits: UsageLimitStatus[] }[] =>
  productSections(limits, limit => limit.product)?.map(group => ({
    key: group.key,
    heading: group.label,
    limits: group.items,
  })) ?? [{ key: '', limits }]

/** "api_key" -> "API key". */
export const groupByLabel = (groupBy: string) =>
  groupBy
    .split(/[\s_-]+/)
    .filter(Boolean)
    .map(word => (ACRONYMS.has(word.toLowerCase()) ? word.toUpperCase() : word.toLowerCase()))
    .join(' ')

/** What the limit counts: its metric's unit ("tokens"), else its name. */
export const limitNoun = (limit: UsageLimitStatus) =>
  limit.unitLabel?.plural || limit.name.toLowerCase()

/** "tokens per API key", or the limit's name when it is not split by group. */
export const limitSubject = (limit: UsageLimitStatus) =>
  limit.groupBy
    ? `${limitNoun(limit)} per ${groupByLabel(limit.groupBy)}`
    : limit.name.toLowerCase()

export const groupLabel = (usage: LimitGroupUsage, fallback: string) => {
  const values = Object.values(usage.group).filter(Boolean)
  return values.length > 0 ? values.join(' · ') : fallback
}

/** The groups at or over the limit, only once the server says the limit is reached (grace included). */
export const limitOverGroups = (limit: UsageLimitStatus) =>
  limit.reached ? limit.groups.filter(g => Number(g.used) >= Number(limit.limit)) : []

export const limitPct = (used: string, limit: string) => clampPct(Number(used), Number(limit))

const capitalize = (text: string) => (text ? text[0].toUpperCase() + text.slice(1) : text)

/** The banner copy for a hard limit a group has used up. */
export const limitReachedCopy = (limit: UsageLimitStatus, freePlan: boolean) => {
  const window = limitWindow(limit)
  const name = limit.name.toLowerCase()
  const title = window ? `${window} ${name} limit reached` : `${capitalize(name)} limit reached`
  const overGroups = limitOverGroups(limit)
  const subject = limit.groupBy && overGroups.length === 1 ? groupLabel(overGroups[0], '') : ''
  const amount = `${decimalStr(limit.limit)}${freePlan ? ' free' : ''} ${limitNoun(limit)}`
  const span =
    window === 'Monthly'
      ? ` for ${boundaryMonth(limit.windowStart)}`
      : window === 'Daily'
        ? ' today'
        : ''
  const resumes = limit.resetsAt ? boundaryDay(limit.resetsAt) : ''
  const text = subject
    ? `${subject} has used all ${amount}${span}.${resumes ? ` Full access for it returns on ${resumes}.` : ''}`
    : `You've used all ${amount}${span}.${resumes ? ` Full access returns on ${resumes}.` : ''}`
  return { title, text }
}

/** The unit's name for this many credits: "1 Email credit", "600 Email credits". */
const creditUnitNoun = (limit: CreditLimitStatus) =>
  Math.abs(Number(limit.remaining)) === 1
    ? limit.unitName || 'credit'
    : limit.unitPluralName || 'credits'

/** "600 Email credits left". */
export const creditsLeft = (limit: CreditLimitStatus) =>
  `${decimalStr(limit.remaining)} ${creditUnitNoun(limit)} left`

/** Nothing left, and usage goes on billed past zero (allow overage) rather than refused. */
export const billedPastBalance = (limit: CreditLimitStatus) =>
  limit.billedPastZero && !limit.exhausted && !(Number(limit.remaining) > 0)

export type CreditLimitTone = 'danger' | 'warn' | 'default'

/**
 * What the limit card reads: once used up under allow overage, "Overage billed", or "Overage billed
 * up to a limit" when a plan caps it (refused past the cap); else the credits left.
 */
export const creditLimitReading = (
  limit: CreditLimitStatus
): { text: string; tone: CreditLimitTone } =>
  limit.exhausted
    ? { text: creditsLeft(limit), tone: 'danger' }
    : billedPastBalance(limit)
      ? {
          text: limit.overageCapped ? 'Overage billed up to a limit' : 'Overage billed',
          tone: 'warn',
        }
      : { text: creditsLeft(limit), tone: limit.warning ? 'warn' : 'default' }

/** The banner copy for a feature its credit balance no longer covers. */
export const creditExhaustedCopy = (limit: CreditLimitStatus) => {
  const plural = limit.unitPluralName || 'credits'
  return {
    title: `No ${plural} left`,
    text: `${limit.name} is unavailable until you add ${plural}.`,
  }
}

/** A new limit typed by the customer, as sent: a positive number or `unlimited`; else undefined. */
export const requestedLimit = (raw: string): string | undefined => {
  const value = raw
    .trim()
    .replace(/[\s,_]/g, '')
    .toLowerCase()
  if (value === 'unlimited') return value
  return /^\d+(\.\d+)?$/.test(value) && Number(value) > 0 ? value : undefined
}
