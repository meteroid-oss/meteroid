import { Button, Collapsible, CollapsibleContent, CollapsibleTrigger, Textarea } from '@md/ui'
import {
  ArrowUpRight,
  BookOpen,
  ChevronDown,
  Github,
  MessagesSquare,
  SquareTerminal,
} from 'lucide-react'
import { FunctionComponent, ReactNode, useCallback, useState } from 'react'
import { useSearchParams } from 'react-router'
import { toast } from 'sonner'

import { LocalId } from '@/components/LocalId'
import { ListPageHeader } from '@/components/layouts/ListPageLayout'
import { slotItems } from '@/edition'
import { DashboardCard, DashboardCardTitle } from '@/features/dashboard/cards/DashboardCard'
import { IdConverter } from '@/features/help/IdConverter'
import { TrialRequest } from '@/features/help/TrialRequest'
import { TRIAL_TOPIC } from '@/features/help/topics'
import { useIsCloud } from '@/hooks/useIsCloud'
import { useTenant } from '@/hooks/useTenant'
import { useQuery } from '@/lib/connectrpc'
import { env } from '@/lib/env'
import { copyToClipboard } from '@/lib/helpers'
import { getCurrentOrganizations } from '@/rpc/api/organizations/v1/organizations-OrganizationsService_connectquery'
import { me } from '@/rpc/api/users/v1/users-UsersService_connectquery'

const copyEmail = () => {
  copyToClipboard('team@meteroid.com')
  toast.success('Email copied to clipboard')
}

const sendFeedback = async (
  feedback: string,
  user: { email: string } | undefined,
  cb: () => void
) => {
  const context = {
    pathName: window.location.pathname,
    isLocalhost: window.location.hostname === 'localhost',
    env: process.env.NODE_ENV,
  }

  try {
    const res = await fetch('https://metero.id/ossapi/feedback', {
      method: 'POST',
      body: JSON.stringify({ feedback, user: user && { email: user.email }, context }),
    })

    if (res.status === 200) {
      toast.success('Sent ! Thanks for your feedback 💚')
      cb()
    } else {
      toast.error('Failed to send feedback, please send us an email at hey@meteroid.com')
    }
  } catch (e) {
    toast.error('Failed to send feedback, please send us an email at hey@meteroid.com')
  }
}

/** A resource on a Home card: its icon, name and one line, opening in a new tab. */
const ResourceCard = ({
  href,
  icon,
  title,
  description,
}: {
  href: string
  icon: ReactNode
  title: string
  description: string
}) => (
  <a href={href} target="_blank" rel="noopener noreferrer" className="group block">
    <DashboardCard
      raised
      className="flex h-full items-start gap-3 p-4 transition-colors group-hover:border-foreground/20"
    >
      <span className="mt-0.5 text-muted-foreground [&>svg]:size-4">{icon}</span>
      <span className="flex min-w-0 flex-1 flex-col gap-1">
        <span className="text-sm font-medium">{title}</span>
        <span className="text-xs text-muted-foreground">{description}</span>
      </span>
      <ArrowUpRight className="size-3.5 text-faint-foreground transition-colors group-hover:text-foreground" />
    </DashboardCard>
  </a>
)

/** One label and its value in the technical context, split by 0.5px rules. */
const ContextRow = ({ label, children }: { label: string; children: ReactNode }) => (
  <div className="flex items-center justify-between gap-4 py-2.5 text-xs">
    <span className="text-muted-foreground">{label}</span>
    {children}
  </div>
)

export const HelpPage: FunctionComponent = () => {
  const [feedback, setFeedback] = useState('')
  const user = useQuery(me)
  const isCloud = useIsCloud()

  const { tenant } = useTenant()
  const currentOrganization = useQuery(getCurrentOrganizations).data
  const organization = currentOrganization?.organization
  const [searchParams] = useSearchParams()
  const topicId = searchParams.get('topic')
  const Notice =
    topicId === TRIAL_TOPIC
      ? TrialRequest
      : slotItems('help.topics').find(item => item.id === topicId)?.Notice
  const prefill = useCallback((text: string) => setFeedback(current => current || text), [])

  const isLocalhost = ['localhost', '127.0.0.1'].includes(window.location.hostname)
  // Admins of the instance's admin organization, in it or in a support session.
  const isOperator =
    (currentOrganization?.isPlatformAdmin || currentOrganization?.supportSession) ?? false
  const showIdConverter = isLocalhost || isOperator
  // The IDs are for Meteroid's support, which only Cloud organizations reach.
  const showTechnicalContext = isCloud === true || isOperator

  return (
    // The list pages' frame: the top bar edge to edge, the canvas under it with its own sides.
    <div data-full-bleed className="flex min-h-0 flex-1 flex-col">
      <ListPageHeader title="Help & feedback" />

      {/* One centred column, at most 800px wide (px-6 inside it, so the content is 752px). */}
      <div className="mx-auto flex w-full max-w-[800px] flex-col gap-4 px-6 pb-10 pt-8">
        {Notice && <Notice key={topicId} prefill={prefill} />}

        {/* Four resources, each on its own card, two by two. */}
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <ResourceCard
            href="https://docs.meteroid.com"
            icon={<BookOpen />}
            title="Documentation"
            description="Guides and the API reference"
          />
          <ResourceCard
            href={`${env.meteroidRestApiUri}/scalar`}
            icon={<SquareTerminal />}
            title="API playground"
            description="Explore and try every call"
          />
          <ResourceCard
            href="https://go.meteroid.com/discord"
            icon={<MessagesSquare />}
            title="Discord"
            description="Chat with the team and the community"
          />
          <ResourceCard
            href="https://github.com/meteroid-oss/meteroid/discussions"
            icon={<Github />}
            title="GitHub Discussions"
            description="Ideas, questions and roadmap"
          />
        </div>

        {/* Feedback, then the technical context under it: too narrow for two columns. */}
        <div className="flex flex-col gap-4">
          <DashboardCard className="flex flex-col gap-4">
            <div className="flex flex-col gap-1.5">
              <DashboardCardTitle>Feedback</DashboardCardTitle>
              <p className="text-[13px] text-muted-foreground">
                Meteroid is built with the community. Let us know what you need.
              </p>
            </div>

            <Textarea
              placeholder="I'd love to see..."
              value={feedback}
              className="min-h-28"
              maxLength={1000}
              onChange={e => setFeedback(e.target.value)}
            />

            <div className="flex items-center justify-between gap-3">
              <span className="text-xs text-muted-foreground">
                or{' '}
                <a
                  className="text-foreground underline decoration-foreground/30 underline-offset-2 hover:decoration-foreground"
                  href="mailto:team@meteroid.com"
                  target="_blank"
                  rel="noopener noreferrer"
                  onClick={() => copyEmail()}
                >
                  email us
                </a>
              </span>
              <div className="flex items-center gap-3">
                <span className="text-xs tabular-nums text-muted-foreground">
                  {feedback.length}/1000
                </span>
                <Button
                  variant="primary"
                  size="sm"
                  disabled={!feedback.length}
                  onClick={() => sendFeedback(feedback, user.data?.user, () => setFeedback(''))}
                >
                  Send
                </Button>
              </div>
            </div>

            <p className="text-[11px] leading-snug text-muted-foreground">
              Sending shares your message, your email address and the current URL path with
              Meteroid, so we can get back to you.
            </p>
          </DashboardCard>

          {showTechnicalContext && (
            <DashboardCard className="flex flex-col gap-3">
              <div className="flex flex-col gap-1.5">
                <DashboardCardTitle>Technical context</DashboardCardTitle>
                <p className="text-xs text-muted-foreground">
                  Share these when reaching out, so we can help you faster.
                </p>
              </div>

              <div className="flex flex-col divide-y-[0.5px] divide-foreground/[0.102] border-t-[0.5px] border-foreground/[0.102]">
                <ContextRow label="Organization ID">
                  {organization ? (
                    <LocalId localId={organization.id} className="max-w-[180px]" />
                  ) : (
                    <span className="text-muted-foreground">—</span>
                  )}
                </ContextRow>
                <ContextRow label="Tenant ID">
                  {tenant ? (
                    <LocalId localId={tenant.id} className="max-w-[180px]" />
                  ) : (
                    <span className="text-muted-foreground">—</span>
                  )}
                </ContextRow>

                {showIdConverter && (
                  <Collapsible className="group">
                    <CollapsibleTrigger className="flex w-full items-center justify-between py-2.5 text-left text-xs">
                      <span className="text-muted-foreground">ID converter</span>
                      <ChevronDown
                        size={14}
                        className="text-muted-foreground transition-transform group-data-[state=open]:rotate-180"
                      />
                    </CollapsibleTrigger>
                    <CollapsibleContent className="pt-1 pb-1">
                      <IdConverter />
                    </CollapsibleContent>
                  </Collapsible>
                )}
              </div>
            </DashboardCard>
          )}
        </div>
      </div>
    </div>
  )
}
