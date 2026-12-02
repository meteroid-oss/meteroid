import { Button, Separator, Skeleton } from '@md/ui'
import { SettingsIcon } from 'lucide-react'
import { useMemo } from 'react'
import { Link } from 'react-router'

import { QuickActions } from '@/features/dashboard/QuickActions'
import { DashboardCard } from '@/features/dashboard/cards/DashboardCard'
import { AttentionCard } from '@/features/dashboard/home/AttentionCard'
import { BiggestMoves } from '@/features/dashboard/home/BiggestMoves'
import { FigureTiles } from '@/features/dashboard/home/FigureTiles'
import { NextThirtyDays } from '@/features/dashboard/home/NextThirtyDays'
import { RangeBar } from '@/features/dashboard/home/RangeBar'
import { RevenueCard } from '@/features/dashboard/home/RevenueCard'
import { useHomeRange } from '@/features/dashboard/home/range'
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

  return (
    <div className="mx-auto flex w-full max-w-[1240px] flex-col gap-4 pt-4 pb-10">
      <header className="flex flex-col gap-3">
        <h1 className="font-display text-2xl leading-none font-medium">
          Good {timeOfDay}
          {username ? `, ${username}` : null}
        </h1>
        <span className="text-[13px] leading-none tracking-[-0.13px] text-foreground/60">
          {date}
        </span>
      </header>
      {!isExpress && <QuickActions />}
      <Separator className="bg-foreground/[0.07]" />
      {showAddressSetup && !isExpress && (
        <DashboardCard>
          <div className="flex items-center justify-between">
            <div>
              <div className="text-sm font-semibold pb-1">Complete your setup</div>
              <div className="text-xs text-muted-foreground">
                Add your business address to start generating invoices
              </div>
            </div>
            <Button variant="primary" size="sm" hasIcon asChild>
              <Link to="settings/merchant">
                <SettingsIcon size={14} />
                Configure
              </Link>
            </Button>
          </div>
        </DashboardCard>
      )}
      <AttentionCard />
      {permissions.isLoading ? (
        <Skeleton height={124} className="w-full rounded-[6px]" />
      ) : (
        <>
          {(analytics || !isExpress) && (
            <RangeBar
              range={range}
              onRangeChange={setRange}
              showRange={analytics}
              showAside={!isExpress}
            />
          )}
          {analytics && <FigureTiles range={range} />}
          {!isExpress && (
            <>
              {analytics && (
                <div className="grid grid-cols-1 gap-4 lg:grid-cols-3">
                  <RevenueCard range={range} className="lg:col-span-2" />
                  <BiggestMoves range={range} />
                </div>
              )}
              <NextThirtyDays />
            </>
          )}
        </>
      )}
    </div>
  )
}
