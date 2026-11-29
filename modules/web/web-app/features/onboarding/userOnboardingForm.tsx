import { createConnectQueryKey, useMutation } from '@connectrpc/connect-query'
import { Button, Form, InputFormField, SelectFormField, SelectItem } from '@md/ui'
import { useQueryClient } from '@tanstack/react-query'
import { useMemo } from 'react'

import { OnboardingStep } from '@/features/onboarding/OnboardingStep'
import { useZodForm } from '@/hooks/useZodForm'
import { schemas } from '@/lib/schemas'
import { AccountValues } from '@/lib/schemas/me'
import { me, onboardMe } from '@/rpc/api/users/v1/users-UsersService_connectquery'

interface UserOnboardingFormProps {
  asksAboutUser: boolean
  /** The profile as already saved, when the step is revisited (Back from the workspace). */
  defaultValues?: Partial<AccountValues>
  /** After saving, when the page doesn't move on by itself (a revisit). */
  onDone?: () => void
}

/** What the profile step saved, for a revisit: `me` doesn't return how they heard of us. */
export const PROFILE_DRAFT_KEY = 'md.onboarding.profile'

export const UserOnboardingForm = ({
  asksAboutUser,
  defaultValues,
  onDone,
}: UserOnboardingFormProps) => {
  const queryClient = useQueryClient()

  const schema = useMemo(() => schemas.me.accountSchema(asksAboutUser), [asksAboutUser])
  const methods = useZodForm({
    schema,
    defaultValues: defaultValues ?? {},
    mode: 'onSubmit',
  })

  const onboardMeMut = useMutation(onboardMe, {
    onSuccess: async res => {
      if (res.user) {
        queryClient.invalidateQueries({
          queryKey: createConnectQueryKey({
            schema: me,
            cardinality: undefined,
          }),
        })
      }
    },
  })

  const onSubmit = async (data: AccountValues) => {
    await onboardMeMut.mutateAsync({
      firstName: data.firstName,
      lastName: data.lastName,
      department: asksAboutUser ? data.department : undefined,
      heardFrom: asksAboutUser ? data.heardFrom : undefined,
    })
    sessionStorage.setItem(PROFILE_DRAFT_KEY, JSON.stringify(data))
    onDone?.()
  }

  return (
    <Form {...methods}>
      <form onSubmit={methods.handleSubmit(onSubmit)} className="flex flex-1 flex-col">
        <OnboardingStep
          title="Create your profile"
          description="Tell us a little about yourself, so your team knows who's who."
          actions={
            <Button
              variant="primary"
              type="submit"
              disabled={!methods.formState.isValid || onboardMeMut.isPending}
            >
              Continue
            </Button>
          }
        >
          <div className="grid grid-cols-2 gap-3">
            <InputFormField
              name="firstName"
              label="First name"
              control={methods.control}
              placeholder="John"
              autoFocus
            />
            <InputFormField
              name="lastName"
              label="Last name"
              control={methods.control}
              placeholder="Doe"
            />
          </div>
          {asksAboutUser && (
            <div className="flex flex-col gap-4">
              <SelectFormField
                name="department"
                label="Which department do you work in?"
                control={methods.control}
                placeholder="Product, finance etc"
              >
                <SelectItem value="founder">Founder</SelectItem>
                <SelectItem value="revenue">Revenue / Finance</SelectItem>
                <SelectItem value="engineering">Engineering</SelectItem>
                <SelectItem value="product">Product</SelectItem>
                <SelectItem value="other">Other</SelectItem>
              </SelectFormField>

              <SelectFormField
                name="heardFrom"
                label="How did you learn about us?"
                control={methods.control}
                placeholder="Google, Github etc"
              >
                <SelectItem value="search">Search engine</SelectItem>
                <SelectItem value="linkedin">Linkedin</SelectItem>
                <SelectItem value="github">Github</SelectItem>
                <SelectItem value="blog">Blogging platform</SelectItem>
                <SelectItem value="referral">Referral</SelectItem>
                <SelectItem value="other">Other</SelectItem>
              </SelectFormField>
            </div>
          )}
        </OnboardingStep>
      </form>
    </Form>
  )
}
