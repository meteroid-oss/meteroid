# 客户邮件 — 固定文案及默认催款提醒内容。术语见 meteroid-invoicing/l10n/GLOSSARY.md。
# $company = 实体品牌名称，$number = 单据编号，$amount = 已格式化的金额，$legal_name = 实体法定名称。

## Invoice ready (kind invoice_ready)
invoice-ready-subject = 您的{ $company }发票已开具
invoice-ready-heading = 您的发票已开具

## Receipt (kind invoice_paid)
invoice-paid-subject = 您的{ $company }付款收据
invoice-paid-heading = 感谢您的付款！

## Quote (kind quote_ready)
quote-ready-subject = 来自{ $company }的报价单 { $number }
quote-ready-heading = 您收到了一份报价单

## Quote signature code (one-time code before signing)
quote-signature-code-subject = 您签署报价单 { $number } 的验证码
quote-signature-code-heading = 您的签署验证码
quote-signature-code-intro = 请输入此验证码以签署来自{ $company }的报价单 { $number }。验证码将在 { $minutes } 分钟后失效。
quote-signature-code-ignore = 如果您并未尝试签署此报价单，请忽略本邮件。

## Quote discussion (a message or a change request)
quote-message-subject = 报价单 { $number } 有新留言
quote-changes-requested-subject = 报价单 { $number } 收到修改请求
quote-message-heading = { $author }就报价单 { $number } 发送了一条留言
quote-changes-requested-heading = { $author }请求修改报价单 { $number }
view-quote = 查看报价单
quote-customer = 客户

## Quote accepted (kind quote_accepted), and its outcome to the team
quote-accepted-subject = 来自{ $company }的报价单 { $number } 已接受
quote-accepted-heading = 报价单已接受
quote-seller = 报价方
quote-accepted-on = 接受日期
view-signed-quote = 查看已签署的报价单
quote-outcome-accepted-subject = { $customer }已接受报价单 { $number }
quote-outcome-declined-subject = { $customer }已拒绝报价单 { $number }

## Credit note (kind credit_note_issued)
credit-note-issued-subject = 您的{ $company }贷项通知单 { $number }
credit-note-issued-heading = 已为您开具贷项通知单

## Payment failed (kind payment_failed)
payment-failed-subject = 发票 { $number } 的付款未能完成
payment-failed-heading = 您的付款未能完成
payment-failed-intro = 请检查您的付款方式，并通过下方链接重新付款。

## Authentication required (kind authentication_required, 3-D Secure)
authentication-required-subject = 请确认发票 { $number } 的付款
authentication-required-heading = 您的银行需要您确认此笔付款
authentication-required-intro = 您的银行要求在扣款 { $amount } 前进行确认，只需几秒钟即可完成。

## Payment method (kind payment_method_requested: billing moved from another provider)
payment-method-requested-subject = 需要您处理：请为您的{ $company }订阅添加付款方式
payment-method-requested-heading = 添加付款方式，以免订阅中断
payment-method-requested-intro = { $company }现已直接为您的订阅计费，不再经由 { $provider }。您的方案和价格保持不变。
payment-method-requested-by = 请在{ $date }前添加付款方式，以确保下一笔付款顺利完成。
payment-method-requested-anytime = 请添加付款方式，以确保下一笔付款顺利完成。
payment-method-requested-hedge = 如果您已添加付款方式，请忽略本邮件。
payment-method-requested-heading-by = 请在{ $date }前添加付款方式
payment-method-moving-intro = { $company }将于{ $date }把您订阅的计费从 { $provider } 转为由{ $company }直接计费。您的方案和价格保持不变。
payment-method-moving-kept-cards = { $provider } 无法转移已保存的银行卡，因此需要您重新添加。今后您的发票将由{ $company }开具，税款也由其计算。
payment-method-moving-no-reuse = 我们无法沿用您在 { $provider } 保存的银行卡，因此需要您重新确认付款方式。
payment-method-moving-paypal = { $provider } 无法转移 PayPal 付款，因此需要您添加付款方式。
payment-method-moving-invoice = 您目前按发票付款。添加付款方式后，款项将自动扣除。
payment-method-link-hedge = 您可通过此链接登录{ $company }的账单门户。如链接已过期，可在页面上申请新链接。如果您已添加付款方式，请忽略本邮件。
payment-method-stop = 停止接收此类提醒
add-payment-method = 添加付款方式

## Summary box labels (no trailing colon: shown as a label/value table)
invoice-number = 发票编号
invoice-date = 开具日期
amount-due = 应付金额
amount-paid = 已付金额
amount-carried = 结转金额
credit-note-number = 贷项通知单编号
amount-credited = 贷记金额
quote-number = 报价单编号
valid-until = 有效期至
# $date = a long localized date, under the headline amount.
due-on = 付款到期日：{ $date }
collected-with-next-invoice = 将随下一张发票收取

## Status badges, next to the headline amount
status-paid = 已付款
status-payment-failed = 付款失败
status-action-required = 需要处理

## Summary headline ($plan = plan name; the plain line when the invoice has none)
invoice-ready-plan-period = 本发票涵盖您的 { $plan } 订阅，服务期为{ $start }至{ $end }。
invoice-ready-plan = 本发票为您的 { $plan } 订阅费用。
invoice-paid-plan-period = 本次付款涵盖您的 { $plan } 订阅，服务期为{ $start }至{ $end }。
invoice-paid-plan = 本次付款为您的 { $plan } 订阅费用。

## Buttons
view-and-pay = 查看并付款
view-invoice = 查看发票
pay-invoice = 立即付款
confirm-payment = 确认付款
update-payment-method = 更新付款方式并付款
view-credit-note = 查看贷项通知单
view-and-sign-quote = 查看并签署报价单

## Layout
already-paid-disregard = 如果您已付款，请忽略本邮件。
powered-by = 由 Meteroid 提供支持
test-mode-notice = 测试模式：由非生产环境发送。

## Seeded default reminder sequence: steps -3 / 0 / +7 / +14, copied into payment_reminder_step.content.
reminder-default-before-subject = 发票 { "{{invoice_number}}" } 将于{ "{{due_date}}" }到期
reminder-default-before-body =
    { "{{customer_name}}" }，您好：

    温馨提示：金额为 { "{{amount_due}}" } 的发票 { "{{invoice_number}}" } 将于{ "{{due_date}}" }到期。

reminder-default-due-subject = 发票 { "{{invoice_number}}" } 今日到期
reminder-default-due-body =
    { "{{customer_name}}" }，您好：

    金额为 { "{{amount_due}}" } 的发票 { "{{invoice_number}}" } 今日到期。如您已付款，感谢您的支持，请忽略本邮件。

reminder-default-overdue-subject = 发票 { "{{invoice_number}}" } 已逾期 { "{{days_overdue}}" } 天
reminder-default-overdue-body =
    { "{{customer_name}}" }，您好：

    我们尚未收到发票 { "{{invoice_number}}" }（{ "{{amount_due}}" }）的付款，该发票已于{ "{{due_date}}" }到期。

reminder-default-final-subject = 最后通知：发票 { "{{invoice_number}}" }
reminder-default-final-body =
    { "{{customer_name}}" }，您好：

    发票 { "{{invoice_number}}" } 现已逾期 { "{{days_overdue}}" } 天。请在 7 天内支付 { "{{amount_due}}" }，以免服务中断。

## Prepaid balance (kinds wallet_balance_low, auto_top_up_failed). $threshold and $amount are formatted money.
wallet-balance-low-subject = 您的{ $company }预付余额不足
wallet-balance-low-heading = 您的预付余额不足
wallet-balance-low-intro = 您的可用余额已低于 { $threshold }。请及时充值，以免影响服务使用。
auto-top-up-failed-subject = 您的{ $company }自动充值扣款失败
auto-top-up-failed-heading = 您的自动充值扣款失败
auto-top-up-failed-intro = 我们未能扣款 { $amount } 为您的余额充值。请手动充值并检查您的付款方式。
auto-top-up-suspended-subject = 您的{ $company }余额自动充值已暂停
auto-top-up-suspended-heading = 自动充值已暂停
auto-top-up-suspended-intro = 由于付款出现问题，金额为 { $amount } 的自动充值已暂停。请检查您的付款方式和充值设置以恢复自动充值。
wallet-balance-low-intro-contact = 您的可用余额已低于 { $threshold }。请联系{ $company }充值。
auto-top-up-failed-intro-contact = 我们未能扣款 { $amount } 为您的余额充值。请检查您的付款方式，或联系{ $company }充值。
auto-top-up-suspended-intro-contact = 由于付款出现问题，金额为 { $amount } 的自动充值已暂停。请联系{ $company }恢复自动充值。
auto-top-up-reversed-intro = 由于一笔充值付款中有 { $amount } 已被退款或发生争议，自动充值已暂停。请检查您的付款方式和充值设置以恢复自动充值。
auto-top-up-reversed-intro-contact = 由于一笔充值付款中有 { $amount } 已被退款或发生争议，自动充值已暂停。请联系{ $company }恢复自动充值。
available-balance = 可用余额
alert-threshold = 提醒阈值
top-up-amount = 充值金额
reversed-payment-amount = 已退款或有争议的金额
status-low-balance = 余额不足
status-paused = 已暂停

## 支出上限（类型 spend_limit_threshold、spend_limit_reached）。$level 为百分比，$limit 为格式化金额，$date 为长日期。
spend-limit-threshold-subject = 您在 { $company } 的用量费用已达到支出上限的 { $level }
spend-limit-threshold-heading = 您的用量费用已达到支出上限的 { $level }
spend-limit-threshold-intro = 您本计费周期的用量费用已达到 { $limit } 支出上限的 { $level }，包括尚未开票的用量。
spend-limit-reached-subject = 您在 { $company } 的用量费用已达到支出上限
spend-limit-reached-heading = 您的用量费用已达到支出上限
spend-limit-reached-intro = 您本计费周期的用量费用已达到 { $limit } 的支出上限，包括尚未开票的用量。
spend-limit-notify-only = 此上限仅发送提醒：超出后您的使用仍会继续。
spend-limit-stops-ahead = 达到此上限后，您的使用将暂停至 { $date } 或直到上限提高。
spend-limit-stops-now = 您的使用已暂停至 { $date } 或直到上限提高。
spend-limit-stops-ahead-open = 达到此上限后，您的使用将暂停，直到上限提高。
spend-limit-stops-now-open = 您的使用已暂停，直到上限提高。
spend-limit-spend = 本期用量费用
spend-limit-amount = 支出上限
spend-limit-resets = 重置日期
notification-level = 通知阈值
period-start = 周期开始
period-end = 周期结束
status-spend-limit-alert = 支出上限提醒
status-spend-limit-reached = 已达支出上限

## Subscription cancellation (kind subscription_cancelled). $plan is the plan name.
subscription-cancelled-subject = 您的{ $company }订阅取消已确认
subscription-cancelled-heading = 已确认取消
subscription-cancelled-intro = 您的 { $plan } 订阅将保持有效，直至下方所示的服务最后一天。
cancellation-received = 取消申请受理时间
# $date = a long localized date, $time = HH:MM in UTC.
cancellation-received-at = { $date } { $time }（UTC）
last-day-of-service = 服务最后一天

feature-request-subject = 关于您向 { $company } 提交的请求的最新消息
feature-request-accepted-heading = 您的请求已被接受
feature-request-declined-heading = 关于您的请求的最新消息
feature-request-features = 请求内容
feature-request-status = 状态
feature-request-status-accepted = 已接受
feature-request-status-declined = 已拒绝

## Expiring card (kind payment_method_expiring). $method is e.g. "Visa •••• 4242", $date a long localized date.
payment-method-expiring-subject = 您在{ $company }的付款方式即将过期
payment-method-expiring-heading = 您的银行卡即将过期
payment-method-expiring-intro = 您的 { $method } 将于{ $date }过期。请及时更新，以免订阅续订中断。
payment-method-label = 付款方式
payment-method-expires = 有效期至
update-card = 更新付款方式

## Renewal reminder (kind renewal_reminder). $plan is the plan name, $date a long localized date.
renewal-reminder-renewing-subject = 您的{ $company }订阅即将续订
renewal-reminder-renewing-heading = 您的订阅即将续订
renewal-reminder-renewing-intro = 您的 { $plan } 订阅将于{ $date }自动续订。
renewal-reminder-ending-subject = 您的{ $company }订阅即将到期
renewal-reminder-ending-heading = 您的订阅即将到期
renewal-reminder-ending-intro = 您的 { $plan } 订阅将于{ $date }到期。如需继续使用，请联系我们。
renewal-reminder-renews-on = 续订日期
renewal-reminder-ends-on = 到期日期
renewal-reminder-next-term-ends = 下一期结束日期
renewal-reminder-price-change = 价格调整
# $percent = the uplift, as a decimal.
renewal-reminder-uplift = +{ $percent }%
renewal-reminder-opt-out-by = 取消续订截止日期

## Trials (kinds trial_ending, trial_started, trial_ended). $plan and $next are plan names, $date a long
## localized date (a trial's end: the day billing starts), $amount formatted money, $interval e.g. "per month".
trial-ending-subject = 您的{ $company }试用期将于{ $date }结束
trial-ending-heading = 您的试用期即将结束
trial-ending-charged-intro = 您的 { $plan } 试用期将于{ $date }结束，届时将从您已保存的付款方式中扣款 { $amount }。
trial-ending-charged-intro-no-amount = 您的 { $plan } 试用期将于{ $date }结束，届时将开始通过您已保存的付款方式计费。
trial-ending-invoiced-intro = 您的 { $plan } 试用期将于{ $date }结束，届时将按您通常的付款条件开具首张发票，金额为 { $amount }。
trial-ending-invoiced-intro-no-amount = 您的 { $plan } 试用期将于{ $date }结束，届时将开始计费，并按您通常的付款条件开具发票。
trial-ending-ends-intro = 您的 { $plan } 试用期将于{ $date }结束，您的订阅也将随之终止，不会产生任何费用。
trial-ending-switches-intro = 您的 { $plan } 试用期将于{ $date }结束，届时您的订阅将转为 { $next } 方案。
trial-ending-no-method-heading = 请添加付款方式以保留您的订阅
trial-ending-no-method-intro = 您的 { $plan } 试用期将于{ $date }结束，但您尚未保存付款方式。
trial-ending-no-method-await = 若未添加，您的订阅将暂停，直至首张发票付清。
trial-ending-no-method-cancel = 若未添加，您的订阅将于{ $date }终止。
trial-ending-no-method-switch = 若未添加，您的订阅将于{ $date }转为 { $next } 方案。
trial-ending-no-method-ask = 请在{ $date }前添加付款方式，以继续使用 { $plan }。
trial-manage-before = 在{ $date }前，您可以通过账单门户更改或取消订阅。
trial-first-payment = 首次付款
trial-first-invoice = 首张发票
trial-charged-on = 扣款日期：{ $date }
trial-invoiced-on = 发票开具日期：{ $date }
trial-plan = 方案
trial-starts-on = 试用期开始日期
trial-ends-on = 试用期结束日期
trial-ended-on = 试用期结束日期
trial-next-plan = 后续方案
trial-started-subject = 您的{ $company }试用期已开始
trial-started-heading = 您的试用期已开始
trial-started-intro = 您的 { $plan } 试用期将于{ $date }结束。此后将从您已保存的付款方式中{ $interval }扣款 { $amount }，直至您取消订阅。
trial-started-intro-no-amount = 您的 { $plan } 试用期将于{ $date }结束。此后将开始通过您已保存的付款方式计费，直至您取消订阅。
trial-after-trial = 试用期结束后
trial-charged-from = { $date }起{ $interval }
trial-per-month = 每月
trial-per-quarter = 每季度
trial-per-half-year = 每半年
trial-per-year = 每年
trial-ended-subject = 您的{ $company }试用期已结束
trial-ended-heading = 您的试用期已结束
trial-ended-cancelled-intro = 您的 { $plan } 试用期已于{ $date }结束，您的订阅也随之终止，未产生任何费用。
trial-ended-switched-intro = 您的试用期已于{ $date }结束，您的订阅现已转为 { $plan } 方案。
trial-ended-awaiting-payment-intro = 您的 { $plan } 试用期已于{ $date }结束。请添加付款方式并支付首张发票，以继续您的订阅。
manage-subscription = 管理订阅
view-plans = 查看方案
## Price change notice (kind price_change_notice). $plan is the plan name, $date a long localized date.
price-change-notice-subject = 您的{ $company }价格将于{ $date }调整
price-change-notice-heading = 您的价格即将调整
price-change-notice-intro = 自{ $date }起，您的 { $plan } 订阅将按新价格计费。
price-change-notice-caption = 根据您近期的用量估算，每月金额（不含税）
price-change-notice-today = 当前
price-change-notice-from = { $date }起
price-change-notice-questions = 如有疑问，请直接回复本邮件，我们将为您解答。
price-change-notice-billing = 计费周期
price-change-notice-billing-change = { $to }（原为{ $from }）
price-change-notice-period-month = 按月
price-change-notice-period-quarter = 按季度
price-change-notice-period-half-year = 每半年
price-change-notice-period-year = 按年
price-change-notice-caption-recurring = 每月固定费用，已扣除折扣，不含税。用量费用按实际使用计费。
price-change-notice-caption-quarter = 每季度固定费用，已扣除折扣，不含税。用量费用按实际使用计费。
price-change-notice-caption-half-year = 每半年固定费用，已扣除折扣，不含税。用量费用按实际使用计费。
price-change-notice-caption-year = 每年固定费用，已扣除折扣，不含税。用量费用按实际使用计费。
price-change-notice-per-unit = { $name }（单价）
## Rollout review (to an account owner). $rollout is the rollout's name, $count the accounts to review.
rollout-review-subject = { $count ->
   *[other] { $rollout } 中有 { $count } 个您负责的账户待审核
}
rollout-review-rollout = 发布
rollout-review-accounts = 待审核账户
rollout-review-intro = 已安排一次价格调整。请对您负责的每个账户选择接受、调整或保持不变：在您决定之前，任何账户都不会变更。
rollout-review-cta = 审核我的账户
rollout-review-due = 截止日期
rollout-review-intro-keep = 已安排一次价格调整。请在 { $date } 前对每个账户选择接受、调整或保持不变：届时未决定的账户将保持不变。
rollout-review-intro-accept = 已安排一次价格调整。请在 { $date } 前对每个账户选择接受、调整或保持不变：届时未决定的账户将按提议调整。
rollout-review-reminder-subject = { $count ->
   *[other] { $rollout } 中仍有 { $count } 个账户需在 { $date } 前审核
}
price-change-withdrawn-subject = { $company } 原定于 { $date } 的价格调整已取消
price-change-withdrawn-heading = 您的价格保持不变
price-change-withdrawn-intro = 我们此前通知的、自 { $date } 起对您 { $plan } 订阅的价格调整将不会生效。您将继续按当前价格计费。
price-change-withdrawn-caption = 您的订阅
price-change-withdrawn-plan = 套餐
price-change-withdrawn-prices = 价格
price-change-withdrawn-unchanged = 不变
