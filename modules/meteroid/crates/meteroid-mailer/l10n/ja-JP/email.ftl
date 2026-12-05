# 顧客向けメール — 固定文言とデフォルトの支払いリマインダー文面。用語は meteroid-invoicing/l10n/GLOSSARY.md に従う。
# $company = エンティティのブランド名、$number = 書類番号、$amount = 書式設定済みの金額、$legal_name = エンティティの正式名称。

## Invoice ready (kind invoice_ready)
invoice-ready-subject = { $company }より請求書をお送りします
invoice-ready-heading = 請求書を発行しました

## Receipt (kind invoice_paid)
invoice-paid-subject = { $company }の領収書
invoice-paid-heading = お支払いありがとうございます

## Quote (kind quote_ready)
quote-ready-subject = { $company }からの見積書{ $number }
quote-ready-heading = 見積書が届きました

## Quote signature code (one-time code before signing)
quote-signature-code-subject = 見積書{ $number }に署名するための確認コード
quote-signature-code-heading = 署名用の確認コード
quote-signature-code-intro = { $company }からの見積書{ $number }に署名するには、このコードを入力してください。有効期限は{ $minutes }分です。
quote-signature-code-ignore = この見積書への署名にお心当たりのない場合は、本メールを破棄していただいて差し支えございません。

## Quote discussion (a message or a change request)
quote-message-subject = 見積書{ $number }に新しいメッセージがあります
quote-changes-requested-subject = 見積書{ $number }に修正依頼があります
quote-message-heading = { $author }さんから見積書{ $number }についてメッセージが届きました
quote-changes-requested-heading = { $author }さんから見積書{ $number }の修正依頼が届きました
view-quote = 見積書を表示
quote-customer = お客様

## Quote accepted (kind quote_accepted), and its outcome to the team
quote-accepted-subject = { $company }からの見積書{ $number }が承諾されました
quote-accepted-heading = 見積書が承諾されました
quote-seller = 発行元
quote-accepted-on = 承諾日
view-signed-quote = 署名済みの見積書を表示
quote-outcome-accepted-subject = { $customer }が見積書{ $number }を承諾しました
quote-outcome-declined-subject = { $customer }が見積書{ $number }を辞退しました

## Credit note (kind credit_note_issued)
credit-note-issued-subject = { $company }のクレジットノート{ $number }
credit-note-issued-heading = クレジットノートを発行しました

## Payment failed (kind payment_failed)
payment-failed-subject = 請求書{ $number }のお支払いを処理できませんでした
payment-failed-heading = お支払いを処理できませんでした
payment-failed-intro = お支払い方法をご確認のうえ、以下のリンクから再度お支払いください。

## Authentication required (kind authentication_required, 3-D Secure)
authentication-required-subject = 請求書{ $number }のお支払いの確認をお願いします
authentication-required-heading = このお支払いにはカード会社による本人認証が必要です
authentication-required-intro = { $amount }の請求の前に、ご利用のカード会社から本人認証が求められています。認証は数秒で完了します。

## Payment method (kind payment_method_requested: billing moved from another provider)
payment-method-requested-subject = 【ご対応のお願い】{ $company }のサブスクリプションのお支払い方法をご登録ください
payment-method-requested-heading = サブスクリプションを継続するため、お支払い方法をご登録ください
payment-method-requested-intro = { $company }は、{ $provider }に代わり、サブスクリプションのご請求を直接行うようになりました。プランと料金に変更はありません。
payment-method-requested-by = 次回のお支払いを滞りなく行うため、{ $date }までにお支払い方法をご登録ください。
payment-method-requested-anytime = 次回のお支払いを滞りなく行うため、お支払い方法をご登録ください。
payment-method-requested-hedge = すでにご登録済みの場合は、本メールと行き違いになりましたことをご容赦ください。
payment-method-requested-heading-by = { $date }までにお支払い方法をご登録ください
payment-method-moving-intro = { $company }は{ $date }に、サブスクリプションのご請求を{ $provider }経由から{ $company }による直接請求に切り替えます。プランと料金に変更はありません。
payment-method-moving-kept-cards = { $provider }から保存済みのカード情報を引き継ぐことができないため、改めてご登録をお願いいたします。今後の請求書は{ $company }から発行され、税額も{ $company }が計算します。
payment-method-moving-no-reuse = { $provider }に保存されたカードを引き続きご利用いただけないため、カードのご確認をお願いいたします。
payment-method-moving-paypal = { $provider }からPayPalでのお支払いを引き継ぐことができないため、お支払い方法のご登録をお願いいたします。
payment-method-moving-invoice = 現在は請求書払いをご利用いただいています。お支払い方法をご登録いただくと、自動で決済されるようになります。
payment-method-link-hedge = このリンクから{ $company }の請求ポータルにログインできます。有効期限が切れている場合は、ページから新しいリンクをリクエストできます。すでにお支払い方法をご登録済みの場合は、本メールと行き違いになりましたことをご容赦ください。
payment-method-stop = これらのリマインダーを停止する
add-payment-method = お支払い方法を登録する

## Summary box labels (no trailing colon: shown as a label/value table)
invoice-number = 請求書番号
invoice-date = 発行日
amount-due = ご請求金額
amount-paid = お支払い金額
amount-carried = 繰越額
credit-note-number = クレジットノート番号
amount-credited = クレジット金額
quote-number = 見積番号
valid-until = 有効期限
# $date = a long localized date, under the headline amount.
due-on = お支払期限：{ $date }
collected-with-next-invoice = 次回のご請求に繰り越し

## Status badges, next to the headline amount
status-paid = お支払い済み
status-payment-failed = お支払い失敗
status-action-required = 要対応

## Summary headline ($plan = plan name; the plain line when the invoice has none)
invoice-ready-plan-period = この請求書は、{ $start }から{ $end }までの{ $plan }のご利用分です。
invoice-ready-plan = この請求書は、{ $plan }のご利用分です。
invoice-paid-plan-period = このお支払いは、{ $start }から{ $end }までの{ $plan }のご利用分です。
invoice-paid-plan = このお支払いは、{ $plan }のご利用分です。

## Buttons
view-and-pay = 確認して支払う
view-invoice = 請求書を表示
pay-invoice = 請求書を支払う
confirm-payment = お支払いを承認する
update-payment-method = お支払い方法を更新して支払う
view-credit-note = クレジットノートを表示
view-and-sign-quote = 見積書を確認して署名する

## Layout
already-paid-disregard = すでにお支払い済みの場合は、本メールと行き違いになりましたことをご容赦ください。
powered-by = Powered by Meteroid
test-mode-notice = テストメール：本番以外の環境から送信されています。

## Seeded default reminder sequence: steps -3 / 0 / +7 / +14, copied into payment_reminder_step.content.
reminder-default-before-subject = 請求書{ "{{invoice_number}}" }のお支払期限は{ "{{due_date}}" }です
reminder-default-before-body =
    { "{{customer_name}}" } 様

    いつもご利用いただき、誠にありがとうございます。

    請求書{ "{{invoice_number}}" }（{ "{{amount_due}}" }）のお支払期限は{ "{{due_date}}" }です。お手続きをお願いいたします。

reminder-default-due-subject = 請求書{ "{{invoice_number}}" }のお支払期限は本日です
reminder-default-due-body =
    { "{{customer_name}}" } 様

    いつもご利用いただき、誠にありがとうございます。

    請求書{ "{{invoice_number}}" }（{ "{{amount_due}}" }）のお支払期限は本日です。すでにお支払いいただいている場合は、本メールと行き違いになりましたことをご容赦ください。

reminder-default-overdue-subject = 請求書{ "{{invoice_number}}" }のお支払期限を{ "{{days_overdue}}" }日過ぎています
reminder-default-overdue-body =
    { "{{customer_name}}" } 様

    いつもご利用いただき、誠にありがとうございます。

    { "{{due_date}}" }がお支払期限の請求書{ "{{invoice_number}}" }（{ "{{amount_due}}" }）について、まだご入金を確認できておりません。お手数ですが、ご確認のほどよろしくお願いいたします。

reminder-default-final-subject = 最終のご案内：請求書{ "{{invoice_number}}" }
reminder-default-final-body =
    { "{{customer_name}}" } 様

    いつもご利用いただき、誠にありがとうございます。

    請求書{ "{{invoice_number}}" }のお支払期限を{ "{{days_overdue}}" }日過ぎています。サービスの停止を避けるため、7日以内に{ "{{amount_due}}" }をお支払いください。

## Prepaid balance (kinds wallet_balance_low, auto_top_up_failed). $threshold and $amount are formatted money.
wallet-balance-low-subject = { $company }の前払い残高が少なくなっています
wallet-balance-low-heading = 前払い残高が少なくなっています
wallet-balance-low-intro = ご利用可能な残高が{ $threshold }を下回りました。引き続きご利用いただくため、クレジットを追加してください。
auto-top-up-failed-subject = { $company }の自動チャージの決済ができませんでした
auto-top-up-failed-heading = 自動チャージの決済ができませんでした
auto-top-up-failed-intro = 残高にクレジットを追加するための{ $amount }の決済ができませんでした。手動でチャージし、お支払い方法をご確認ください。
auto-top-up-suspended-subject = { $company }の残高の自動チャージを一時停止しました
auto-top-up-suspended-heading = 自動チャージを一時停止しました
auto-top-up-suspended-intro = お支払いに問題が発生したため、{ $amount }の自動チャージを一時停止しました。再開するには、お支払い方法とチャージ設定をご確認ください。
wallet-balance-low-intro-contact = ご利用可能な残高が{ $threshold }を下回りました。クレジットの追加については{ $company }にお問い合わせください。
auto-top-up-failed-intro-contact = 残高にクレジットを追加するための{ $amount }の決済ができませんでした。お支払い方法をご確認いただくか、クレジットの追加について{ $company }にお問い合わせください。
auto-top-up-suspended-intro-contact = お支払いに問題が発生したため、{ $amount }の自動チャージを一時停止しました。再開については{ $company }にお問い合わせください。
auto-top-up-reversed-intro = チャージのお支払いのうち{ $amount }が返金または異議申し立ての対象となったため、自動チャージを一時停止しました。再開するには、お支払い方法とチャージ設定をご確認ください。
auto-top-up-reversed-intro-contact = チャージのお支払いのうち{ $amount }が返金または異議申し立ての対象となったため、自動チャージを一時停止しました。再開については{ $company }にお問い合わせください。
available-balance = ご利用可能な残高
alert-threshold = 通知のしきい値
top-up-amount = チャージ金額
reversed-payment-amount = 返金・異議申し立て額
status-low-balance = 残高わずか
status-paused = 一時停止中

## 利用上限（種類 spend_limit_threshold、spend_limit_reached）。$level はパーセンテージ、$limit は書式化された金額、$date は長い形式の日付です。
spend-limit-threshold-subject = { $company } の従量料金が利用上限の { $level } に達しました
spend-limit-threshold-heading = 従量料金が利用上限の { $level } に達しました
spend-limit-threshold-intro = 今回の請求期間の従量料金が、利用上限 { $limit } の { $level } に達しました（未請求の利用分を含みます）。
spend-limit-reached-subject = { $company } の従量料金が利用上限に達しました
spend-limit-reached-heading = 従量料金が利用上限に達しました
spend-limit-reached-intro = 今回の請求期間の従量料金が、利用上限 { $limit } に達しました（未請求の利用分を含みます）。
spend-limit-notify-only = この上限は通知のみを行います。上限を超えてもご利用は継続されます。
spend-limit-stops-ahead = この上限に達すると、{ $date } まで、または上限が引き上げられるまでご利用が停止されます。
spend-limit-stops-now = { $date } まで、または上限が引き上げられるまでご利用が停止されています。
spend-limit-stops-ahead-open = この上限に達すると、上限が引き上げられるまでご利用が停止されます。
spend-limit-stops-now-open = 上限が引き上げられるまでご利用が停止されています。
spend-limit-spend = 今期の従量料金
spend-limit-amount = 利用上限
spend-limit-resets = リセット日
notification-level = 通知レベル
period-start = 期間開始日
period-end = 期間終了日
status-spend-limit-alert = 利用上限の通知
status-spend-limit-reached = 利用上限に到達

## Subscription cancellation (kind subscription_cancelled). $plan is the plan name.
subscription-cancelled-subject = { $company }の解約手続きが完了しました
subscription-cancelled-heading = 解約を承りました
subscription-cancelled-intro = { $plan }のサブスクリプションは、下記のサービス最終日までご利用いただけます。
cancellation-received = 解約受付日時
# $date = a long localized date, $time = HH:MM in UTC.
cancellation-received-at = { $date } { $time }（UTC）
last-day-of-service = サービス最終日

feature-request-subject = { $company }へのリクエストに関するお知らせ
feature-request-accepted-heading = リクエストが承認されました
feature-request-declined-heading = リクエストに関するお知らせ
feature-request-features = リクエスト内容
feature-request-status = ステータス
feature-request-status-accepted = 承認済み
feature-request-status-declined = 却下

## Expiring card (kind payment_method_expiring). $method is e.g. "Visa •••• 4242", $date a long localized date.
payment-method-expiring-subject = { $company }にご登録のお支払い方法の有効期限が近づいています
payment-method-expiring-heading = ご登録のカードの有効期限が近づいています
payment-method-expiring-intro = { $method }の有効期限は{ $date }です。サブスクリプションを中断なく更新するため、お支払い方法を更新してください。
payment-method-label = お支払い方法
payment-method-expires = 有効期限
update-card = お支払い方法を更新する

## Renewal reminder (kind renewal_reminder). $plan is the plan name, $date a long localized date.
renewal-reminder-renewing-subject = { $company }のサブスクリプションはまもなく更新されます
renewal-reminder-renewing-heading = サブスクリプションはまもなく更新されます
renewal-reminder-renewing-intro = { $plan }のサブスクリプションは{ $date }に自動更新されます。
renewal-reminder-ending-subject = { $company }のサブスクリプションはまもなく終了します
renewal-reminder-ending-heading = サブスクリプションはまもなく終了します
renewal-reminder-ending-intro = { $plan }のサブスクリプションは{ $date }に終了します。継続をご希望の場合はお問い合わせください。
renewal-reminder-renews-on = 更新日
renewal-reminder-ends-on = 終了日
renewal-reminder-next-term-ends = 次回契約期間の終了日
renewal-reminder-price-change = 料金の変更
# $percent = the uplift, as a decimal.
renewal-reminder-uplift = +{ $percent }%
renewal-reminder-opt-out-by = 更新停止の申し出期限

## Trials (kinds trial_ending, trial_started, trial_ended). $plan and $next are plan names, $date a long
## localized date (a trial's end: the day billing starts), $amount formatted money, $interval e.g. "per month".
trial-ending-subject = { $company }のトライアルは{ $date }に終了します
trial-ending-heading = トライアルの終了が近づいています
trial-ending-charged-intro = { $plan }のトライアルは{ $date }に終了します。終了後、ご登録のお支払い方法に{ $amount }が請求されます。
trial-ending-charged-intro-no-amount = { $plan }のトライアルは{ $date }に終了します。終了後、ご登録のお支払い方法へのご請求が始まります。
trial-ending-invoiced-intro = { $plan }のトライアルは{ $date }に終了します。終了後、通常のお支払い条件で{ $amount }の初回の請求書が発行されます。
trial-ending-invoiced-intro-no-amount = { $plan }のトライアルは{ $date }に終了します。終了後、通常のお支払い条件で請求書によるご請求が始まります。
trial-ending-ends-intro = { $plan }のトライアルは{ $date }に終了し、サブスクリプションも同時に終了します。料金は発生しません。
trial-ending-switches-intro = { $plan }のトライアルは{ $date }に終了します。終了後、サブスクリプションは{ $next }プランに切り替わります。
trial-ending-no-method-heading = サブスクリプションを継続するため、お支払い方法をご登録ください
trial-ending-no-method-intro = { $plan }のトライアルは{ $date }に終了しますが、お支払い方法が登録されていません。
trial-ending-no-method-await = ご登録がない場合、初回の請求書のお支払いが完了するまでサブスクリプションは一時停止されます。
trial-ending-no-method-cancel = ご登録がない場合、サブスクリプションは{ $date }に終了します。
trial-ending-no-method-switch = ご登録がない場合、サブスクリプションは{ $date }に{ $next }プランに切り替わります。
trial-ending-no-method-ask = { $plan }を引き続きご利用いただくには、{ $date }までにお支払い方法をご登録ください。
trial-manage-before = { $date }までは、請求ポータルからサブスクリプションの変更や解約ができます。
trial-first-payment = 初回のお支払い
trial-first-invoice = 初回の請求書
trial-charged-on = 請求日：{ $date }
trial-invoiced-on = 請求書発行日：{ $date }
trial-plan = プラン
trial-starts-on = トライアル開始日
trial-ends-on = トライアル終了日
trial-ended-on = トライアル終了日
trial-next-plan = 次のプラン
trial-started-subject = { $company }のトライアルが始まりました
trial-started-heading = トライアルが始まりました
trial-started-intro = { $plan }のトライアルは{ $date }に終了します。終了後は解約されるまで、ご登録のお支払い方法に{ $interval }、{ $amount }が請求されます。
trial-started-intro-no-amount = { $plan }のトライアルは{ $date }に終了します。終了後はご登録のお支払い方法へのご請求が始まり、解約されるまで継続します。
trial-after-trial = トライアル終了後
trial-charged-from = { $date }から{ $interval }
trial-per-month = 毎月
trial-per-quarter = 3か月ごと
trial-per-half-year = 6か月ごと
trial-per-year = 毎年
trial-ended-subject = { $company }のトライアルが終了しました
trial-ended-heading = トライアルが終了しました
trial-ended-cancelled-intro = { $plan }のトライアルは{ $date }に終了し、サブスクリプションも同時に終了しました。料金は発生していません。
trial-ended-switched-intro = トライアルは{ $date }に終了しました。サブスクリプションは{ $plan }プランに切り替わりました。
trial-ended-awaiting-payment-intro = { $plan }のトライアルは{ $date }に終了しました。サブスクリプションを継続するには、お支払い方法をご登録のうえ、初回の請求書をお支払いください。
manage-subscription = サブスクリプションを管理する
view-plans = プランを表示
## Price change notice (kind price_change_notice). $plan is the plan name, $date a long localized date.
price-change-notice-subject = { $company }の料金が{ $date }から変更されます
price-change-notice-heading = 料金が変更されます
price-change-notice-intro = { $date }より、{ $plan }のサブスクリプションは新しい料金でのご請求となります。
price-change-notice-caption = 最近のご利用状況にもとづく月額（税抜）
price-change-notice-today = 現在
price-change-notice-from = { $date }から
price-change-notice-questions = ご不明な点がございましたら、本メールにご返信ください。
price-change-notice-billing = 請求周期
price-change-notice-billing-change = { $to }（変更前: { $from }）
price-change-notice-period-month = 月払い
price-change-notice-period-quarter = 四半期払い
price-change-notice-period-half-year = 半年払い
price-change-notice-period-year = 年払い
price-change-notice-caption-recurring = 割引適用後・税抜の毎月の定額料金です。従量課金はご利用に応じて請求されます。
price-change-notice-caption-quarter = 割引適用後・税抜の四半期ごとの定額料金です。従量課金はご利用に応じて請求されます。
price-change-notice-caption-half-year = 割引適用後・税抜の半年ごとの定額料金です。従量課金はご利用に応じて請求されます。
price-change-notice-caption-year = 割引適用後・税抜の年間の定額料金です。従量課金はご利用に応じて請求されます。
price-change-notice-per-unit = { $name }（単価）
## Rollout review (to an account owner). $rollout is the rollout's name, $count the accounts to review.
rollout-review-subject = { $count ->
   *[other] { $rollout }で確認が必要なアカウント: { $count }件
}
rollout-review-rollout = ロールアウト
rollout-review-accounts = 確認するアカウント
rollout-review-intro = 料金変更が予定されています。各アカウントについて、承認・調整・据え置きのいずれかを選んでください。決定するまで変更は行われません。
rollout-review-cta = アカウントを確認する
rollout-review-due = 期限
rollout-review-intro-keep = 料金変更が予定されています。{ $date }までに各アカウントの承認・調整・据え置きを決めてください。期限までに決定されないアカウントは現状のままとなります。
rollout-review-intro-accept = 料金変更が予定されています。{ $date }までに各アカウントの承認・調整・据え置きを決めてください。期限までに決定されないアカウントは提案どおりに変更されます。
rollout-review-reminder-subject = { $count ->
   *[other] { $rollout }で未確認のアカウントが{ $count }件あります（期限: { $date }）
}
price-change-withdrawn-subject = { $company }の{ $date }からの料金変更は取り消されました
price-change-withdrawn-heading = 料金は変わりません
price-change-withdrawn-intro = { $date }からお知らせしていた{ $plan }のサブスクリプションの料金変更は行われません。現在の料金のままご利用いただけます。
price-change-withdrawn-caption = ご契約内容
price-change-withdrawn-plan = プラン
price-change-withdrawn-prices = 料金
price-change-withdrawn-unchanged = 変更なし
