import { Button, Skeleton, cn } from '@md/ui'
import { SettingsIcon } from 'lucide-react'
import { Fragment, useMemo } from 'react'
import { Link } from 'react-router'

import { QuickActions } from '@/features/dashboard/QuickActions'
import { AttentionCard } from '@/features/dashboard/home/AttentionCard'
import { NextThirtyDays } from '@/features/dashboard/home/NextThirtyDays'
import { OverviewSection } from '@/features/dashboard/home/OverviewSection'
import { useHomeRange } from '@/features/dashboard/home/range'
import { CONTAINER } from '@/features/pricing/lines/editorStyles'
import { useInvoicingEntity } from '@/features/settings/hooks/useInvoicingEntity'
import { useIsExpressOrganization } from '@/hooks/useIsExpressOrganization'
import { usePermissions } from '@/hooks/usePermissions'
import { useSyncQueries } from '@/hooks/useSyncQueries'
import { useQuery } from '@/lib/connectrpc'
import { me } from '@/rpc/api/users/v1/users-UsersService_connectquery'

export const Dashboard = () => {
  // Auto-refresh queries based on URL params (e.g., ?_sync=stats after onboarding)
  useSyncQueries()
  const isExpress = useIsExpressOrganization()
  const { defaultEntity, isLoading: isLoadingEntity } = useInvoicingEntity()
  const [range, setRange] = useHomeRange()
  const permissions = usePermissions()
  const analytics = permissions.has('analytics:read')

  const username = useQuery(me)?.data?.user?.firstName

  const date = useMemo(
    () =>
      new Date().toLocaleDateString('en-US', {
        weekday: 'long',
        year: 'numeric',
        month: 'long',
        day: 'numeric',
      }),
    []
  )

  const timeOfDay = useMemo(() => {
    const hour = new Date().getHours()
    if (hour > 18 || hour < 4) return 'evening'
    if (hour > 12) return 'afternoon'
    return 'morning'
  }, [])

  const showAddressSetup = useMemo(() => {
    if (isLoadingEntity || !defaultEntity) return false
    return !defaultEntity.addressLine1 || !defaultEntity.city
  }, [defaultEntity, isLoadingEntity])

  // One reading order: act (Needs attention), check (Overview), look ahead (Next 30 days); a
  // divider before each section, 32px on either side.
  const sections = [
    <AttentionCard key="attention" />,
    permissions.isLoading ? (
      <Skeleton key="overview" height={124} className="w-full rounded-md" />
    ) : analytics ? (
      <OverviewSection
        key="overview"
        range={range}
        onRangeChange={setRange}
        chart={!isExpress}
        aside={!isExpress}
      />
    ) : null,
    !isExpress && !permissions.isLoading ? <NextThirtyDays key="next-30" /> : null,
  ].filter(Boolean)

  return (
    <div className="mx-auto flex w-full max-w-[1040px] flex-col gap-8 pb-10 pt-4">
      <header className="flex flex-col gap-4">
        <div className="flex flex-col gap-3">
          <h1 className="font-display text-2xl font-medium leading-none">
            Good {timeOfDay}
            {username ? `, ${username}` : null}
          </h1>
          <span className="text-[13px] leading-none tracking-[-0.13px] text-foreground/60">
            {date}
          </span>
        </div>
        {!isExpress && <QuickActions />}
      </header>
      {showAddressSetup && !isExpress && (
        <div className={cn(CONTAINER, 'flex items-center gap-3 py-3 pl-3.5 pr-3')}>
          <div className="flex min-w-0 flex-1 flex-col gap-0.5">
            <span className="text-[13px] font-medium">Complete your setup</span>
            <span className="text-xs text-muted-foreground">
              Add your business address to start generating invoices
            </span>
          </div>
          <Button variant="primary" size="sm" hasIcon asChild>
            <Link to="settings/merchant">
              <SettingsIcon size={14} />
              Add address
            </Link>
          </Button>
        </div>
      )}
      {sections.map((section, i) => (
        <Fragment key={i}>
          <div aria-hidden className="border-t-[0.5px] border-foreground/12" />
          {section}
        </Fragment>
      ))}
    </div>
  )
}
