# Customer emails — fixed strings and the seeded default reminder copy.
# $company = entity brand name, $number = document number, $amount = formatted money, $legal_name = entity legal name.

## Invoice ready (kind invoice_ready)
invoice-ready-subject = Your { $company } invoice is ready
invoice-ready-heading = Your invoice is ready

## Receipt (kind invoice_paid)
invoice-paid-subject = Your { $company } receipt
invoice-paid-heading = Thank you for your payment!

## Quote (kind quote_ready)
quote-ready-subject = Quote { $number } from { $company }
quote-ready-heading = You've received a quote

## Quote signature code (one-time code before signing)
quote-signature-code-subject = Your code to sign quote { $number }
quote-signature-code-heading = Your signature code
quote-signature-code-intro = Enter this code to sign quote { $number } from { $company }. It expires in { $minutes } minutes.
quote-signature-code-ignore = If you did not try to sign this quote, you can ignore this email.

## Quote discussion (a message or a change request)
quote-message-subject = New message on quote { $number }
quote-changes-requested-subject = Changes requested on quote { $number }
quote-message-heading = { $author } sent a message about quote { $number }
quote-changes-requested-heading = { $author } requested changes to quote { $number }
view-quote = View quote
quote-customer = Customer

## Quote accepted (kind quote_accepted), and its outcome to the team
quote-accepted-subject = Quote { $number } from { $company } is accepted
quote-accepted-heading = Your quote is accepted
quote-seller = From
quote-accepted-on = Accepted on
view-signed-quote = View signed quote
quote-outcome-accepted-subject = { $customer } accepted quote { $number }
quote-outcome-declined-subject = { $customer } declined quote { $number }

## Credit note (kind credit_note_issued)
credit-note-issued-subject = Your { $company } credit note { $number }
credit-note-issued-heading = A credit note was issued

## Payment failed (kind payment_failed)
payment-failed-subject = Payment for invoice { $number } could not be processed
payment-failed-heading = Your payment could not be processed
payment-failed-intro = Please check your payment method and retry the payment using the link below.

## Authentication required (kind authentication_required, 3-D Secure)
authentication-required-subject = Please confirm your payment for invoice { $number }
authentication-required-heading = Your bank needs you to confirm this payment
authentication-required-intro = Your bank asked for a confirmation before charging { $amount }. It only takes a few seconds.

## Payment method (kind payment_method_requested: billing moved from another provider)
payment-method-requested-subject = Action needed: add a payment method for your { $company } subscription
payment-method-requested-heading = Add a payment method to keep your subscription
payment-method-requested-intro = { $company } now bills your subscription directly instead of { $provider }. Your plan and price stay the same.
payment-method-requested-by = Please add a payment method before { $date } so that your next payment goes through.
payment-method-requested-anytime = Please add a payment method so that your next payment goes through.
payment-method-requested-hedge = If you have already added one, you can disregard this email.
payment-method-requested-heading-by = Add a payment method before { $date }
payment-method-moving-intro = { $company } is moving your subscription's billing from { $provider } to { $company } directly on { $date }. Your plan and price stay the same.
payment-method-moving-kept-cards = { $provider } can't transfer saved cards, so we need you to add one. Your invoices will come from { $company }, which also calculates the tax.
payment-method-moving-no-reuse = We can't reuse the card saved at { $provider }, so we need you to confirm one.
payment-method-moving-paypal = { $provider } can't transfer PayPal payments, so we need you to add a payment method.
payment-method-moving-invoice = You pay by invoice today. Add a payment method so that your payments are taken automatically.
payment-method-link-hedge = This link signs you in to your billing portal for { $company }. If it has expired, you can request a new one from the page. If you have already added a payment method, you can ignore this email.
payment-method-stop = Stop these reminders
add-payment-method = Add a payment method

## Summary box labels (no trailing colon: shown as a label/value table)
invoice-number = Invoice number
invoice-date = Invoice date
amount-due = Amount due
amount-paid = Amount paid
amount-carried = Carried forward
credit-note-number = Credit note number
amount-credited = Amount credited
quote-number = Quote number
valid-until = Valid until
# $date = a long localized date, under the headline amount.
due-on = Due { $date }
collected-with-next-invoice = Collected with your next invoice

## Status badges, next to the headline amount
status-paid = Paid
status-payment-failed = Payment failed
status-action-required = Action required

## Summary headline ($plan = plan name; the plain line when the invoice has none)
invoice-ready-plan-period = This invoice covers your { $plan } subscription from { $start } to { $end }.
invoice-ready-plan = This invoice is for your { $plan } subscription.
invoice-paid-plan-period = This payment covers your { $plan } subscription from { $start } to { $end }.
invoice-paid-plan = This payment is for your { $plan } subscription.

## Buttons
view-and-pay = View and pay
view-invoice = View invoice
pay-invoice = Pay invoice
confirm-payment = Confirm payment
update-payment-method = Update payment method and pay
view-credit-note = View credit note
view-and-sign-quote = View and sign quote

## Layout
already-paid-disregard = If you have already paid, please disregard this email.
powered-by = Powered by Meteroid
test-mode-notice = Test mode: sent from a non-production environment.

## Seeded default reminder sequence: steps -3 / 0 / +7 / +14, copied into payment_reminder_step.content.
reminder-default-before-subject = Invoice { "{{invoice_number}}" } is due on { "{{due_date}}" }
reminder-default-before-body =
    Hi { "{{customer_name}}" },

    A quick heads-up: invoice { "{{invoice_number}}" } for { "{{amount_due}}" } is due on { "{{due_date}}" }.

reminder-default-due-subject = Invoice { "{{invoice_number}}" } is due today
reminder-default-due-body =
    Hi { "{{customer_name}}" },

    Invoice { "{{invoice_number}}" } for { "{{amount_due}}" } is due today. If you already paid, thank you and please ignore this email.

reminder-default-overdue-subject = Invoice { "{{invoice_number}}" } is { "{{days_overdue}}" } days overdue
reminder-default-overdue-body =
    Hi { "{{customer_name}}" },

    We haven't received payment for invoice { "{{invoice_number}}" } ({ "{{amount_due}}" }), which was due on { "{{due_date}}" }.

reminder-default-final-subject = Final notice: invoice { "{{invoice_number}}" }
reminder-default-final-body =
    Hi { "{{customer_name}}" },

    Invoice { "{{invoice_number}}" } is now { "{{days_overdue}}" } days overdue. Please pay { "{{amount_due}}" } within 7 days to avoid any interruption of service.

## Prepaid balance (kinds wallet_balance_low, auto_top_up_failed). $threshold and $amount are formatted money.
wallet-balance-low-subject = Your { $company } prepaid balance is running low
wallet-balance-low-heading = Your prepaid balance is running low
wallet-balance-low-intro = Your available balance is below { $threshold }. Add credit to keep your usage covered.
auto-top-up-failed-subject = Your { $company } automatic top-up could not be charged
auto-top-up-failed-heading = Your automatic top-up could not be charged
auto-top-up-failed-intro = We could not charge { $amount } to add credit to your balance. Please top up manually and check your payment method.
auto-top-up-suspended-subject = Automatic top-ups of your { $company } balance are paused
auto-top-up-suspended-heading = Automatic top-ups are paused
auto-top-up-suspended-intro = Your automatic top-up of { $amount } is paused after a payment problem. Review your payment method and top-up settings to resume it.
wallet-balance-low-intro-contact = Your available balance is below { $threshold }. Contact { $company } to add credit.
auto-top-up-failed-intro-contact = We could not charge { $amount } to add credit to your balance. Please check your payment method, or contact { $company } to add credit.
auto-top-up-suspended-intro-contact = Your automatic top-up of { $amount } is paused after a payment problem. Contact { $company } to resume it.
auto-top-up-reversed-intro = Automatic top-ups are paused because { $amount } of a top-up payment was refunded or disputed. Review your payment method and top-up settings to resume them.
auto-top-up-reversed-intro-contact = Automatic top-ups are paused because { $amount } of a top-up payment was refunded or disputed. Contact { $company } to resume them.
available-balance = Available balance
alert-threshold = Alert threshold
top-up-amount = Top-up amount
reversed-payment-amount = Refunded or disputed
status-low-balance = Low balance
status-paused = Paused

## Spend limit (kinds spend_limit_threshold, spend_limit_reached). $level is a percentage, $limit formatted money, $date a long date.
spend-limit-threshold-subject = Your { $company } usage charges reached { $level } of your spend limit
spend-limit-threshold-heading = Your usage charges reached { $level } of your spend limit
spend-limit-threshold-intro = Your usage charges this billing period reached { $level } of your { $limit } spend limit, usage not invoiced yet included.
spend-limit-reached-subject = Your { $company } usage charges reached your spend limit
spend-limit-reached-heading = Your usage charges reached your spend limit
spend-limit-reached-intro = Your usage charges this billing period reached your { $limit } spend limit, usage not invoiced yet included.
spend-limit-notify-only = This limit only sends alerts: your usage continues past it.
spend-limit-stops-ahead = At this limit, your usage stops until { $date } or until the limit is raised.
spend-limit-stops-now = Your usage stops until { $date } or until the limit is raised.
spend-limit-stops-ahead-open = At this limit, your usage stops until the limit is raised.
spend-limit-stops-now-open = Your usage stops until the limit is raised.
spend-limit-spend = Usage charges this period
spend-limit-amount = Spend limit
spend-limit-resets = Resets on
notification-level = Notification level
period-start = Period start
period-end = Period end
status-spend-limit-alert = Spend limit alert
status-spend-limit-reached = Spend limit reached

## Subscription cancellation (kind subscription_cancelled). $plan is the plan name.
subscription-cancelled-subject = Your { $company } cancellation is confirmed
subscription-cancelled-heading = Cancellation confirmed
subscription-cancelled-intro = Your { $plan } subscription stays active until the last day of service below.
cancellation-received = Cancellation received
# $date = a long localized date, $time = HH:MM in UTC.
cancellation-received-at = { $date } at { $time } UTC
last-day-of-service = Last day of service

## Feature request answered (kind feature_request_resolved); the operator's message is the intro.
feature-request-subject = An update on your { $company } request
feature-request-accepted-heading = Your request was accepted
feature-request-declined-heading = An update on your request
feature-request-features = Requested
feature-request-status = Status
feature-request-status-accepted = Accepted
feature-request-status-declined = Declined

## Expiring card (kind payment_method_expiring). $method is e.g. "Visa •••• 4242", $date a long localized date.
payment-method-expiring-subject = Your payment method for { $company } expires soon
payment-method-expiring-heading = Your card expires soon
payment-method-expiring-intro = Your { $method } expires on { $date }. Update it so your subscription keeps renewing without interruption.
payment-method-label = Payment method
payment-method-expires = Expires
update-card = Update payment method

## Renewal reminder (kind renewal_reminder). $plan is the plan name, $date a long localized date.
renewal-reminder-renewing-subject = Your { $company } subscription renews soon
renewal-reminder-renewing-heading = Your subscription renews soon
renewal-reminder-renewing-intro = Your { $plan } subscription renews automatically on { $date }.
renewal-reminder-ending-subject = Your { $company } subscription ends soon
renewal-reminder-ending-heading = Your subscription ends soon
renewal-reminder-ending-intro = Your { $plan } subscription ends on { $date }. Contact us to keep it running.
renewal-reminder-renews-on = Renews on
renewal-reminder-ends-on = Ends on
renewal-reminder-next-term-ends = Next term ends
renewal-reminder-price-change = Price change
# $percent = the uplift, as a decimal.
renewal-reminder-uplift = +{ $percent } %
renewal-reminder-opt-out-by = Opt out by

## Trials (kinds trial_ending, trial_started, trial_ended). $plan and $next are plan names, $date a long
## localized date (a trial's end: the day billing starts), $amount formatted money, $interval e.g. "per month".
trial-ending-subject = Your { $company } trial ends on { $date }
trial-ending-heading = Your trial ends soon
trial-ending-charged-intro = Your { $plan } trial ends on { $date }. Your payment method on file will then be charged { $amount }.
trial-ending-charged-intro-no-amount = Your { $plan } trial ends on { $date }. Billing then starts on your payment method on file.
trial-ending-invoiced-intro = Your { $plan } trial ends on { $date }. Your first invoice, of { $amount }, will then be issued with your usual payment terms.
trial-ending-invoiced-intro-no-amount = Your { $plan } trial ends on { $date }. Billing then starts, invoiced with your usual payment terms.
trial-ending-ends-intro = Your { $plan } trial ends on { $date }, and your subscription ends with it. Nothing will be charged.
trial-ending-switches-intro = Your { $plan } trial ends on { $date }. Your subscription then moves to the { $next } plan.
trial-ending-no-method-heading = Add a payment method to keep your subscription
trial-ending-no-method-intro = Your { $plan } trial ends on { $date } and no payment method is on file.
trial-ending-no-method-await = Without one, your subscription is paused until its first invoice is paid.
trial-ending-no-method-cancel = Without one, your subscription ends on { $date }.
trial-ending-no-method-switch = Without one, your subscription moves to the { $next } plan on { $date }.
trial-ending-no-method-ask = Add one before { $date } to continue on { $plan }.
trial-manage-before = You can change or cancel your subscription from your billing portal before { $date }.
trial-first-payment = First payment
trial-first-invoice = First invoice
trial-charged-on = Charged on { $date }
trial-invoiced-on = Invoiced on { $date }
trial-plan = Plan
trial-starts-on = Trial started
trial-ends-on = Trial ends
trial-ended-on = Trial ended
trial-next-plan = Next plan
trial-started-subject = Your { $company } trial has started
trial-started-heading = Your trial has started
trial-started-intro = Your { $plan } trial ends on { $date }. Your payment method on file will then be charged { $amount } { $interval } until you cancel.
trial-started-intro-no-amount = Your { $plan } trial ends on { $date }. Billing then starts on your payment method on file until you cancel.
trial-after-trial = After your trial
trial-charged-from = { $interval } from { $date }
trial-per-month = per month
trial-per-quarter = every 3 months
trial-per-half-year = every 6 months
trial-per-year = per year
trial-ended-subject = Your { $company } trial has ended
trial-ended-heading = Your trial has ended
trial-ended-cancelled-intro = Your { $plan } trial ended on { $date }, and your subscription ended with it. Nothing was charged.
trial-ended-switched-intro = Your trial ended on { $date }. Your subscription is now on the { $plan } plan.
trial-ended-awaiting-payment-intro = Your { $plan } trial ended on { $date }. Add a payment method and pay your first invoice to continue your subscription.
manage-subscription = Manage subscription
view-plans = View plans
## Price change notice (kind price_change_notice). $plan is the plan name, $date a long localized date.
price-change-notice-subject = Your { $company } prices change on { $date }
price-change-notice-heading = Your prices are changing
price-change-notice-intro = From { $date }, your { $plan } subscription is billed at new prices.
price-change-notice-caption = Based on your recent usage, per month before tax
price-change-notice-caption-recurring = Recurring charges per month, after discounts, before tax. Usage is billed as you use it.
price-change-notice-caption-quarter = Recurring charges per quarter, after discounts, before tax. Usage is billed as you use it.
price-change-notice-caption-half-year = Recurring charges per half-year, after discounts, before tax. Usage is billed as you use it.
price-change-notice-caption-year = Recurring charges per year, after discounts, before tax. Usage is billed as you use it.
price-change-notice-per-unit = { $name } (per unit)
price-change-notice-today = Today
price-change-notice-from = From { $date }
price-change-notice-questions = Questions? Reply to this email and we will help.
price-change-notice-billing = Billing
price-change-notice-billing-change = { $to }, instead of { $from }
price-change-notice-period-month = monthly
price-change-notice-period-quarter = quarterly
price-change-notice-period-half-year = every 6 months
price-change-notice-period-year = yearly
## Rollout review (to an account owner). $rollout is the rollout's name, $count the accounts to review.
rollout-review-subject = { $count ->
    [one] One of your accounts to review in { $rollout }
   *[other] { $count } of your accounts to review in { $rollout }
}
rollout-review-rollout = Rollout
rollout-review-accounts = Accounts to review
rollout-review-intro = A price change was scheduled. Accept, adjust or keep each of your accounts: none moves before you decide.
rollout-review-cta = Review my accounts
rollout-review-due = Decide by
rollout-review-intro-keep = A price change was scheduled. Accept, adjust or keep each of your accounts by { $date }: those not decided by then stay where they are.
rollout-review-intro-accept = A price change was scheduled. Accept, adjust or keep each of your accounts by { $date }: those not decided by then move as proposed.
rollout-review-reminder-subject = { $count ->
    [one] One account still to review in { $rollout } by { $date }
   *[other] { $count } accounts still to review in { $rollout } by { $date }
}
price-change-withdrawn-subject = Your { $company } price change on { $date } is cancelled
price-change-withdrawn-heading = Your prices stay the same
price-change-withdrawn-intro = The price change we announced for { $date } on your { $plan } subscription will not happen. You keep your current prices.
price-change-withdrawn-caption = Your subscription
price-change-withdrawn-plan = Plan
price-change-withdrawn-prices = Prices
price-change-withdrawn-unchanged = Unchanged
