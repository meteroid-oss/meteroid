# Glossary: Chinese (Simplified) and Japanese

Terms used across the invoice, credit note, quote and email bundles
(`meteroid-invoicing/l10n`, `meteroid-mailer/l10n`, the quote bundles). Keep new strings on
these terms, so a document and the email that carries it use the same words.

## Style

- Full-width punctuation inside CJK text: `：` `（）` `、` `，` `。`. Half-width digits and
  Latin letters.
- PDF bundles (invoice, credit note, quote): no space between CJK and Latin text or digits.
  Typst adds the spacing itself, and a typed space would double it.
- Emails: HTML adds no CJK/Latin spacing. Chinese sets names and dates, which may be
  Chinese, straight against the text (`您的{ $company }发票已开具`, `将于{ $date }到期`) and
  keeps a space around codes and amounts (`报价单 { $number }`). Japanese uses none
  (`{ $company }より請求書をお送りします`).
- Labels end in a full-width colon (`原因：`, `理由：`), never `: `.
- Dates come from code (`2026年11月22日`), never written in a bundle.
- Statutory citations keep article numbers and statute abbreviations verbatim (`CGI`, `CIVA`,
  `MWSTG/LTVA`, `DPR`, `2006/112/EC`). Translate the surrounding sentence only.
- `税`/`税額` for generic tax keys; `增值税`/`付加価値税` only where the key means VAT. A
  Japanese seller's VAT rows read `日本消费税`/`消費税` (`tax-name-vat-jp`), its tax-inclusive
  line `税込み`.
- Japanese addresses the customer politely (`ご請求金額`, `お支払期限`, `お客様`).

## Terms

| English | zh-CN | ja-JP |
|---|---|---|
| Invoice (document title) | 发票 | 請求書 |
| invoice (in running text) | 发票 | 請求書 |
| Credit note | 贷项通知单 | クレジットノート |
| Quote | 报价单 | 見積書 |
| Invoice number | 发票编号 | 請求書番号 |
| Issue date | 开具日期 | 発行日 |
| Issued (an invoice) | 开具 | 発行 |
| Due date | 付款到期日 | お支払期限 |
| Amount due | 应付金额 | ご請求金額 |
| Total due | 应付总额 | ご請求金額 |
| Subtotal | 小计 | 小計 |
| Total | 合计 | 合計 |
| Amount (excl. tax) | 金额（不含税） | 金額（税抜） |
| Unit price | 单价 | 単価 |
| Quantity | 数量 | 数量 |
| Tax rate | 税率 | 税率 |
| Tax (amount) | 税额 | 税額 |
| VAT | 增值税 | 付加価値税 |
| Consumption tax (Japanese seller) | 日本消费税 | 消費税 |
| Tax included | 含税 | 税込み |
| Tax not applicable | 不征税 | 課税対象外 |
| Tax exempt | 免税 | 非課税（免税 is zero-rated export only） |
| VAT ID (seller / customer) | 卖方 / 买方增值税号 | 販売者 / 購入者のVAT番号 |
| Reverse charge | 反向征收 | リバースチャージ |
| Bill to / customer | 客户 | 請求先 / お客様 |
| Bill from | 开票方 | 請求元 |
| Discount | 折扣 | 割引 |
| Credit (balance, prepaid) | 额度 / 余额 | クレジット / 残高 |
| Credited amount | 贷记金额 | クレジット金額 |
| Debt cancellation (credit note) | 欠款抵销 | ご請求の取消 |
| Refund | 退款 | 返金 |
| Payment terms | 付款条件 | お支払い条件 |
| Payment method | 付款方式 | お支払い方法 |
| Paid / Unpaid | 已付款 / 未付款 | お支払い済み / 未払い |
| Purchase order | 采购订单号 | 注文番号 |
| Billing period | 计费周期 | 請求期間 |
| Subscription | 订阅 | サブスクリプション |
| Usage | 用量 | ご利用分 / 従量課金 |
| Top-up | 充值 | チャージ |
| Used (credits) | 已使用 | 使用済み |
| Pay (button) | 立即付款 | 請求書を支払う |
| Quote sender (From) | 报价方 | 発行元 |
| Accepted (quote) | 已接受 | 承諾済み |
| Revision (quote) | 版本 | 改訂番号 |
| Countersigner | 会签人 | 連署者 |
| Minimum (quantity) | 最少 | 最低 |
| Typed (signature) | 输入姓名 | 氏名入力 |
| Budget | 预算 | 予算 |

The Chinese title is 发票, as foreign sellers' invoices read: 商业发票 is the customs export
document. These are not PRC fapiao, so no wording may suggest one (红字发票, 开票系统).
