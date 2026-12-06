import { useQuery } from '@connectrpc/connect-query'
import { cn } from '@md/ui'
import { Outlet, useLocation } from 'react-router'
import { match } from 'ts-pattern'

import { AsciiArt } from '@/components/empty-state/AsciiArt'
import { MeteroidTitle } from '@/components/svg'
import { useIsCloud } from '@/hooks/useIsCloud'
import { useLogout } from '@/hooks/useLogout'
import { me } from '@/rpc/api/users/v1/users-UsersService_connectquery'
import { useForceTheme } from 'providers/ThemeProvider'

import type { SceneName } from '@/components/empty-state/renderers'

/**
 * The onboarding's frame: one narrow column centred on the page, nothing beside it. Each step
 * opens with one of the empty states' ASCII scenes, small and quiet, then its form; the steps'
 * progress sits under it.
 */
export const OnboardingLayout = () => {
  useForceTheme('dark')

  const meQuery = useQuery(me)
  const isCloud = useIsCloud()
  const logout = useLogout()
  const { pathname } = useLocation()

  const email = meQuery.data?.user?.email

  const currentStep = match(pathname)
    .with('/onboarding/user', () => 0)
    .with('/onboarding/organization', () => 1)
    .when(
      path => path.startsWith('/onboarding/demo/'),
      () => 2
    )
    .otherwise(() => 0)
  // Self-hosted onboarding ends with the optional demo data step.
  const steps = isCloud === false || currentStep === 2 ? [0, 1, 2] : [0, 1]

  // One scene per step: you (a badge with a person), your workspace (the meteoroid), sample data
  // coming in (rising bars), your team around you (a planet and its moon).
  const scene: SceneName = match(pathname)
    .with('/onboarding/organization', () => 'workspace' as const)
    .with('/onboarding/invite', () => 'subscriptions' as const)
    .when(
      path => path.startsWith('/onboarding/demo/'),
      () => 'reports' as const
    )
    .otherwise(() => 'customers' as const)

  return (
    <div className="dark relative flex min-h-screen flex-col bg-black">
      <header className="flex items-center justify-between px-6 py-5">
        <MeteroidTitle forceTheme="dark" />
        <div className="text-xs">
          <span className="mr-1.5 text-muted-foreground">Logged in as {email}</span>
          <button
            type="button"
            className="text-foreground underline decoration-foreground/30 underline-offset-2 hover:decoration-foreground"
            onClick={() => logout()}
          >
            Log out
          </button>
        </div>
      </header>

      <main className="flex flex-1 flex-col items-center justify-center px-6 pb-16">
        <div className="flex w-full max-w-[400px] flex-col items-center">
          {/* Keyed on the scene, so the next step's fades in. */}
          <AsciiArt
            key={scene}
            scene={scene}
            fontSize={6}
            className="mb-6 duration-700 animate-in fade-in"
          />
          <div className="flex w-full flex-col">
            <Outlet />
          </div>
        </div>

        {/* The steps: the current one a wider pill, sliding as it moves on. */}
        <div
          role="img"
          aria-label={`Step ${currentStep + 1} of ${steps.length}`}
          className="mt-12 flex items-center gap-1.5"
        >
          {steps.map(step => (
            <span
              key={step}
              className={cn(
                'h-1.5 rounded-full transition-[width,background-color] duration-500 ease-[cubic-bezier(0.22,1,0.36,1)] motion-reduce:transition-none',
                step === currentStep ? 'w-5 bg-white/60' : 'w-1.5 bg-white/15'
              )}
            />
          ))}
        </div>
      </main>
    </div>
  )
}
