import { Button, Form, InputFormField } from '@ui/components'
import { z } from 'zod'

import { OnboardingStep } from '@/features/onboarding/OnboardingStep'
import { useZodForm } from '@/hooks/useZodForm'
import { schemas } from '@/lib/schemas'

export const InviteOnboardingForm = () => {
  const methods = useZodForm({
    schema: schemas.invitation.invitationSchema,
    defaultValues: {},
    mode: 'onSubmit',
  })

  const onSubmit = async (data: z.infer<typeof schemas.invitation.invitationSchema>) =>
    console.log(data)

  return (
    <Form {...methods}>
      <form onSubmit={methods.handleSubmit(onSubmit)} className="flex flex-1 flex-col">
        <OnboardingStep
          eyebrow={
            <span className="inline-flex h-6 items-center rounded-full bg-white/[0.06] px-2.5 text-xs text-muted-foreground">
              Final step
            </span>
          }
          title="Invite your team"
          description="Add the email addresses of the team members and invite them to join."
          actions={
            <>
              <Button variant="primary" type="submit" disabled={!methods.formState.isValid}>
                Get started
              </Button>
              <Button variant="ghost" type="button" className="text-muted-foreground">
                Skip this step
              </Button>
            </>
          }
        >
          <InputFormField name="email" control={methods.control} placeholder="rachel@company.com" />
          <div>
            <Button variant="secondary" size="sm" type="button">
              Add more
            </Button>
          </div>
        </OnboardingStep>
      </form>
    </Form>
  )
}
