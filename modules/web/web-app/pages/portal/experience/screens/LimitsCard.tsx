import { useState } from 'react'

import { compactNumber, decimalStr } from '../format'
import { useCanManagePortal } from '../hooks'
import {
  creditLimitReading,
  groupLabel,
  limitNoun,
  limitOverGroups,
  limitPct,
  limitSections,
  limitSubject,
  limitWindow,
} from '../limits'
import { RequestMoreModal } from '../modals/RequestMoreModal'
import { Card, Eyebrow, LinkButton, Meter, Mono } from '../primitives'
import { boundaryDay, boundaryMonth, dayTime } from '../walletFormat'

import type { CreditLimitStatus, UsageLimitStatus } from '@/rpc/portal/customer/v1/models_pb'

const Resets = ({ limit }: { limit: UsageLimitStatus }) =>
  limit.resetsAt ? (
    <span style={{ fontSize: 12.5, color: 'var(--mtp-text-2)', whiteSpace: 'nowrap' }}>
      resets {boundaryDay(limit.resetsAt)}
    </span>
  ) : null

/** A discreet "Request more" for a limit; hidden from a read-only link. */
const RequestMore = ({ limit }: { limit: UsageLimitStatus }) => {
  const canManage = useCanManagePortal()
  const [open, setOpen] = useState(false)
  if (!canManage) return null
  return (
    <>
      <LinkButton onClick={() => setOpen(true)} style={{ fontSize: 12 }}>
        Request more
      </LinkButton>
      {open && <RequestMoreModal limit={limit} onClose={() => setOpen(false)} />}
    </>
  )
}

const Aside = ({ limit }: { limit: UsageLimitStatus }) => (
  <span style={{ display: 'inline-flex', alignItems: 'baseline', gap: 10 }}>
    <Resets limit={limit} />
    <RequestMore limit={limit} />
  </span>
)

const Unavailable = ({ limit }: { limit: UsageLimitStatus }) => (
  <div style={{ display: 'flex', justifyContent: 'space-between', gap: 12, fontSize: 13 }}>
    <span style={{ color: 'var(--mtp-text-2)' }}>Usage unavailable</span>
    <Mono style={{ whiteSpace: 'nowrap' }}>– / {compactNumber(limit.limit)}</Mono>
  </div>
)

const LimitRows = ({ limit }: { limit: UsageLimitStatus }) => {
  const over = limitOverGroups(limit)
  if (limit.usageUnavailable) return <Unavailable limit={limit} />
  return (
    <>
      {limit.groups.map(usage => {
        const label = groupLabel(usage, limit.name)
        const pct = limitPct(usage.used, limit.limit)
        const reached = over.includes(usage)
        return (
          <div key={label} style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
            <div
              style={{ display: 'flex', justifyContent: 'space-between', gap: 12, fontSize: 13 }}
            >
              <span style={{ minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis' }}>
                {label}
              </span>
              <Mono style={{ whiteSpace: 'nowrap' }}>
                {compactNumber(usage.used)} / {compactNumber(limit.limit)}
              </Mono>
            </div>
            <Meter
              pct={pct}
              height={6}
              tone={reached ? 'danger' : 'default'}
              label={`${label} at ${pct}%`}
            />
          </div>
        )
      })}
    </>
  )
}

const CREDIT_TONE_COLOR = {
  danger: 'var(--mtp-danger)',
  warn: 'var(--mtp-warn-text)',
  default: undefined,
} as const

/** A feature drawing on a credit balance: what is left, styled as a limit near or at its cap. */
const CreditLimitRow = ({ limit }: { limit: CreditLimitStatus }) => {
  const { text, tone } = creditLimitReading(limit)
  return (
    <div style={{ display: 'flex', justifyContent: 'space-between', gap: 12, fontSize: 13 }}>
      <span style={{ minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis' }}>
        {limit.name}
      </span>
      <Mono style={{ whiteSpace: 'nowrap', color: CREDIT_TONE_COLOR[tone] }}>{text}</Mono>
    </div>
  )
}

/** The account's usage caps, per group (e.g. per API key) when split, then its credit-counted limits. */
export const LimitsCard = ({
  limits,
  creditLimits = [],
}: {
  limits: UsageLimitStatus[]
  creditLimits?: CreditLimitStatus[]
}) => {
  if (limits.length === 0 && creditLimits.length === 0) return null
  const single = limits.length === 1 && creditLimits.length === 0 ? limits[0] : undefined
  return (
    <Card style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
      <div
        style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'baseline', gap: 8 }}
      >
        <Eyebrow>{single ? `Limits · ${limitSubject(single)}` : 'Limits'}</Eyebrow>
        {single && <Aside limit={single} />}
      </div>
      {single ? (
        <LimitRows limit={single} />
      ) : (
        limitSections(limits).map(section => (
          <div key={section.key} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
            {section.heading && (
              <span style={{ fontSize: 11.5, fontWeight: 600, color: 'var(--mtp-text-3)' }}>
                {section.heading}
              </span>
            )}
            {section.limits.map(limit => (
              <div key={limit.id} style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
                <div
                  style={{
                    display: 'flex',
                    justifyContent: 'space-between',
                    alignItems: 'baseline',
                    gap: 8,
                  }}
                >
                  <span style={{ fontSize: 12.5, fontWeight: 600, color: 'var(--mtp-text-2)' }}>
                    {limitSubject(limit)}
                  </span>
                  <Aside limit={limit} />
                </div>
                <LimitRows limit={limit} />
              </div>
            ))}
          </div>
        ))
      )}
      {creditLimits.map(limit => (
        <CreditLimitRow key={limit.id} limit={limit} />
      ))}
    </Card>
  )
}

/** The plan's own cap (e.g. Free's monthly tokens), shown in place of the next payment. */
export const PlanLimitCard = ({ limit }: { limit: UsageLimitStatus }) => {
  const used = limit.groups[0]?.used ?? '0'
  const pct = limitPct(used, limit.limit)
  const month = limitWindow(limit) === 'Monthly' ? boundaryMonth(limit.windowStart) : ''
  return (
    <Card style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
      <div
        style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'baseline', gap: 8 }}
      >
        <Eyebrow>
          {limit.name}
          {month ? ` · ${month}` : ''}
        </Eyebrow>
        <Aside limit={limit} />
      </div>
      {limit.usageUnavailable ? (
        <Unavailable limit={limit} />
      ) : (
        <>
          <Mono style={{ fontSize: 30, fontWeight: 600, letterSpacing: '-0.02em' }}>
            {compactNumber(used)}{' '}
            <span style={{ fontSize: 16, color: 'var(--mtp-text-2)' }}>
              / {compactNumber(limit.limit)}
            </span>
          </Mono>
          <Meter
            pct={pct}
            height={10}
            tone={limit.reached ? 'warning' : 'default'}
            label={`${decimalStr(used)} of ${decimalStr(limit.limit)} ${limitNoun(limit)} used`}
          />
        </>
      )}
      {(limit.breakdown.length > 0 || limit.reached) && (
        <div
          style={{
            display: 'flex',
            flexDirection: 'column',
            gap: 6,
            fontSize: 13,
            color: 'var(--mtp-text-2)',
          }}
        >
          {limit.breakdown.map(row => {
            const label = groupLabel(row, limit.name)
            return (
              <div
                key={label}
                style={{ display: 'flex', justifyContent: 'space-between', gap: 12 }}
              >
                <span>{label}</span>
                <Mono>{decimalStr(row.used)}</Mono>
              </div>
            )
          })}
          {limit.reached && (
            <div
              style={{
                display: 'flex',
                justifyContent: 'space-between',
                gap: 12,
                color: 'var(--mtp-warn-text)',
              }}
            >
              <span>Limit reached</span>
              {limit.reachedAt && <span>{dayTime(limit.reachedAt)}</span>}
            </div>
          )}
        </div>
      )}
    </Card>
  )
}
