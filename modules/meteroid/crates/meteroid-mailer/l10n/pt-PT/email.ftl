# Emails a clientes — textos fixos e conteúdo predefinido dos lembretes.
# $company = nome comercial da entidade, $number = número do documento, $amount = montante formatado, $legal_name = denominação social da entidade.

## Invoice ready (kind invoice_ready)
invoice-ready-subject = A sua fatura { $company } está disponível
invoice-ready-heading = A sua fatura está disponível

## Receipt (kind invoice_paid)
invoice-paid-subject = O seu recibo { $company }
invoice-paid-heading = Obrigado pelo seu pagamento!

## Quote (kind quote_ready)
quote-ready-subject = Orçamento { $number } de { $company }
quote-ready-heading = Recebeu um orçamento

## Quote signature code (one-time code before signing)
quote-signature-code-subject = O seu código para assinar o orçamento { $number }
quote-signature-code-heading = O seu código de assinatura
quote-signature-code-intro = Introduza este código para assinar o orçamento { $number } de { $company }. Expira dentro de { $minutes } minutos.
quote-signature-code-ignore = Se não tentou assinar este orçamento, ignore este e-mail.

## Quote discussion (a message or a change request)
quote-message-subject = Nova mensagem sobre o orçamento { $number }
quote-changes-requested-subject = Alterações pedidas ao orçamento { $number }
quote-message-heading = { $author } enviou uma mensagem sobre o orçamento { $number }
quote-changes-requested-heading = { $author } pede alterações ao orçamento { $number }
view-quote = Ver orçamento
quote-customer = Cliente

## Quote accepted (kind quote_accepted), and its outcome to the team
quote-accepted-subject = O orçamento { $number } de { $company } foi aceite
quote-accepted-heading = O seu orçamento foi aceite
quote-seller = De
quote-accepted-on = Aceite em
view-signed-quote = Ver orçamento assinado
quote-outcome-accepted-subject = { $customer } aceitou o orçamento { $number }
quote-outcome-declined-subject = { $customer } recusou o orçamento { $number }

## Credit note (kind credit_note_issued)
credit-note-issued-subject = A sua nota de crédito { $number } de { $company }
credit-note-issued-heading = Foi emitida uma nota de crédito

## Payment failed (kind payment_failed)
payment-failed-subject = Não foi possível processar o pagamento da fatura { $number }
payment-failed-heading = Não foi possível processar o seu pagamento
payment-failed-intro = Verifique o seu método de pagamento e tente novamente através da ligação abaixo.

## Authentication required (kind authentication_required, 3-D Secure)
authentication-required-subject = Confirme o seu pagamento da fatura { $number }
authentication-required-heading = O seu banco pede-lhe que confirme este pagamento
authentication-required-intro = O seu banco pede uma confirmação antes de debitar { $amount }. Demora apenas alguns segundos.

## Método de pagamento (tipo payment_method_requested: a faturação mudou de fornecedor)
payment-method-requested-subject = Ação necessária: adicione um método de pagamento para a sua subscrição { $company }
payment-method-requested-heading = Adicione um método de pagamento para manter a sua subscrição
payment-method-requested-intro = A { $company } passou a faturar a sua subscrição diretamente, em vez de { $provider }. O seu plano e o seu preço mantêm-se.
payment-method-requested-by = Adicione um método de pagamento antes de { $date } para que o seu próximo pagamento seja processado.
payment-method-requested-anytime = Adicione um método de pagamento para que o seu próximo pagamento seja processado.
payment-method-requested-hedge = Se já adicionou um, pode ignorar este e-mail.
payment-method-requested-heading-by = Adicione um método de pagamento antes de { $date }
payment-method-moving-intro = A { $company } vai transferir a faturação da sua subscrição de { $provider } diretamente para a { $company } em { $date }. O seu plano e o seu preço mantêm-se.
payment-method-moving-kept-cards = A { $provider } não consegue transferir os cartões guardados, por isso precisamos que adicione um. As suas faturas passam a ser emitidas pela { $company }, que também calcula o imposto.
payment-method-moving-no-reuse = Não podemos reutilizar o cartão guardado na { $provider }, por isso precisamos que confirme um.
payment-method-moving-paypal = A { $provider } não pode transferir pagamentos PayPal, por isso precisamos que adicione um método de pagamento.
payment-method-moving-invoice = Hoje paga por fatura. Adicione um método de pagamento para que os seus pagamentos sejam cobrados automaticamente.
payment-method-link-hedge = Esta ligação dá-lhe acesso ao seu portal de faturação da { $company }. Se tiver expirado, pode pedir uma nova a partir da página. Se já adicionou um método de pagamento, pode ignorar este email.
payment-method-stop = Deixar de receber estes lembretes
add-payment-method = Adicionar método de pagamento

## Summary box labels (no trailing colon: shown as a label/value table)
invoice-number = Número da fatura
invoice-date = Data de emissão
amount-due = Montante devido
amount-paid = Montante pago
amount-carried = Transitado
credit-note-number = Número da nota de crédito
amount-credited = Montante creditado
quote-number = Número do orçamento
valid-until = Válido até
# $date = a long localized date, under the headline amount.
due-on = Vence a { $date }
collected-with-next-invoice = Cobrado com a sua próxima fatura

## Status badges, next to the headline amount
status-paid = Pago
status-payment-failed = Pagamento falhado
status-action-required = Ação necessária

## Summary headline ($plan = plan name; the plain line when the invoice has none)
invoice-ready-plan-period = Esta fatura abrange a sua subscrição { $plan } de { $start } a { $end }.
invoice-ready-plan = Esta fatura refere-se à sua subscrição { $plan }.
invoice-paid-plan-period = Este pagamento abrange a sua subscrição { $plan } de { $start } a { $end }.
invoice-paid-plan = Este pagamento refere-se à sua subscrição { $plan }.

## Buttons
view-and-pay = Ver e pagar
view-invoice = Ver fatura
pay-invoice = Pagar a fatura
confirm-payment = Confirmar o pagamento
update-payment-method = Atualizar o método de pagamento e pagar
view-credit-note = Ver a nota de crédito
view-and-sign-quote = Ver e assinar o orçamento

## Layout
already-paid-disregard = Se já efetuou o pagamento, ignore este email.
powered-by = Desenvolvido por Meteroid
test-mode-notice = Modo de teste: enviado a partir de um ambiente que não é de produção.

## Seeded default reminder sequence: steps -3 / 0 / +7 / +14, copied into payment_reminder_step.content.
reminder-default-before-subject = A fatura { "{{invoice_number}}" } vence a { "{{due_date}}" }
reminder-default-before-body =
    Olá { "{{customer_name}}" },

    Lembramos que a fatura { "{{invoice_number}}" } no montante de { "{{amount_due}}" } vence a { "{{due_date}}" }.

reminder-default-due-subject = A fatura { "{{invoice_number}}" } vence hoje
reminder-default-due-body =
    Olá { "{{customer_name}}" },

    A fatura { "{{invoice_number}}" } no montante de { "{{amount_due}}" } vence hoje. Se já efetuou o pagamento, agradecemos e pedimos que ignore este email.

reminder-default-overdue-subject = A fatura { "{{invoice_number}}" } está vencida há { "{{days_overdue}}" } dias
reminder-default-overdue-body =
    Olá { "{{customer_name}}" },

    Não recebemos o pagamento da fatura { "{{invoice_number}}" } ({ "{{amount_due}}" }), vencida a { "{{due_date}}" }.

reminder-default-final-subject = Último aviso: fatura { "{{invoice_number}}" }
reminder-default-final-body =
    Olá { "{{customer_name}}" },

    A fatura { "{{invoice_number}}" } está vencida há { "{{days_overdue}}" } dias. Pedimos que liquide { "{{amount_due}}" } no prazo de 7 dias para evitar qualquer interrupção do serviço.

## Saldo pré-pago (tipos wallet_balance_low, auto_top_up_failed). $threshold e $amount são montantes formatados.
wallet-balance-low-subject = O seu saldo pré-pago { $company } está baixo
wallet-balance-low-heading = O seu saldo pré-pago está baixo
wallet-balance-low-intro = O seu saldo disponível é inferior a { $threshold }. Adicione crédito para continuar a cobrir a sua utilização.
auto-top-up-failed-subject = Não foi possível debitar o seu carregamento automático { $company }
auto-top-up-failed-heading = Não foi possível debitar o seu carregamento automático
auto-top-up-failed-intro = Não conseguimos debitar { $amount } para carregar o seu saldo. Carregue o seu saldo manualmente e verifique o seu método de pagamento.
auto-top-up-suspended-subject = Os carregamentos automáticos do seu saldo { $company } estão em pausa
auto-top-up-suspended-heading = Os carregamentos automáticos estão em pausa
auto-top-up-suspended-intro = O seu carregamento automático de { $amount } está em pausa após um problema de pagamento. Verifique o seu método de pagamento e as definições de carregamento para o retomar.
wallet-balance-low-intro-contact = O seu saldo disponível é inferior a { $threshold }. Contacte { $company } para adicionar crédito.
auto-top-up-failed-intro-contact = Não conseguimos debitar { $amount } para carregar o seu saldo. Verifique o seu método de pagamento ou contacte { $company } para adicionar crédito.
auto-top-up-suspended-intro-contact = O seu carregamento automático de { $amount } está em pausa após um problema de pagamento. Contacte { $company } para o retomar.
auto-top-up-reversed-intro = Os carregamentos automáticos estão em pausa porque { $amount } de um pagamento de carregamento foram reembolsados ou contestados. Verifique o seu método de pagamento e as definições de carregamento para os retomar.
auto-top-up-reversed-intro-contact = Os carregamentos automáticos estão em pausa porque { $amount } de um pagamento de carregamento foram reembolsados ou contestados. Contacte { $company } para os retomar.
available-balance = Saldo disponível
alert-threshold = Limite de alerta
top-up-amount = Montante do carregamento
reversed-payment-amount = Reembolsado ou contestado
status-low-balance = Saldo baixo
status-paused = Em pausa

## Limite de gastos (tipos spend_limit_threshold, spend_limit_reached). $level é uma percentagem, $limit um montante formatado, $date uma data por extenso.
spend-limit-threshold-subject = Os seus custos de utilização na { $company } atingiram { $level } do seu limite de gastos
spend-limit-threshold-heading = Os seus custos de utilização atingiram { $level } do seu limite de gastos
spend-limit-threshold-intro = Os seus custos de utilização neste período de faturação atingiram { $level } do seu limite de gastos de { $limit }, incluindo a utilização ainda não faturada.
spend-limit-reached-subject = Os seus custos de utilização na { $company } atingiram o seu limite de gastos
spend-limit-reached-heading = Os seus custos de utilização atingiram o seu limite de gastos
spend-limit-reached-intro = Os seus custos de utilização neste período de faturação atingiram o seu limite de gastos de { $limit }, incluindo a utilização ainda não faturada.
spend-limit-notify-only = Este limite apenas envia alertas: a sua utilização continua para além dele.
spend-limit-stops-ahead = Neste limite, a sua utilização para até { $date } ou até o limite ser aumentado.
spend-limit-stops-now = A sua utilização está parada até { $date } ou até o limite ser aumentado.
spend-limit-stops-ahead-open = Neste limite, a sua utilização para até o limite ser aumentado.
spend-limit-stops-now-open = A sua utilização está parada até o limite ser aumentado.
spend-limit-spend = Custos de utilização do período
spend-limit-amount = Limite de gastos
spend-limit-resets = Repõe a
notification-level = Nível de aviso
period-start = Início do período
period-end = Fim do período
status-spend-limit-alert = Alerta de limite de gastos
status-spend-limit-reached = Limite de gastos atingido

## Cancelamento (tipo subscription_cancelled). $plan é o nome do plano.
subscription-cancelled-subject = O cancelamento da sua subscrição { $company } está confirmado
subscription-cancelled-heading = Cancelamento confirmado
subscription-cancelled-intro = A sua subscrição { $plan } continua ativa até ao último dia de serviço indicado abaixo.
cancellation-received = Cancelamento recebido em
# $date = uma data longa localizada, $time = HH:MM em UTC.
cancellation-received-at = { $date } às { $time } UTC
last-day-of-service = Último dia de serviço

feature-request-subject = Novidades sobre o seu pedido à { $company }
feature-request-accepted-heading = O seu pedido foi aceite
feature-request-declined-heading = Novidades sobre o seu pedido
feature-request-features = Pedido
feature-request-status = Estado
feature-request-status-accepted = Aceite
feature-request-status-declined = Recusado

## Cartão a expirar (tipo payment_method_expiring). $method p. ex. "Visa •••• 4242", $date uma data longa localizada.
payment-method-expiring-subject = O seu método de pagamento para { $company } expira em breve
payment-method-expiring-heading = O seu cartão expira em breve
payment-method-expiring-intro = O seu { $method } expira a { $date }. Atualize-o para que a sua subscrição continue a ser renovada sem interrupções.
payment-method-label = Método de pagamento
payment-method-expires = Expira a
update-card = Atualizar o método de pagamento

## Renewal reminder (kind renewal_reminder). $plan is the plan name, $date a long localized date.
renewal-reminder-renewing-subject = A sua subscrição { $company } renova-se em breve
renewal-reminder-renewing-heading = A sua subscrição renova-se em breve
renewal-reminder-renewing-intro = A sua subscrição { $plan } renova-se automaticamente a { $date }.
renewal-reminder-ending-subject = A sua subscrição { $company } termina em breve
renewal-reminder-ending-heading = A sua subscrição termina em breve
renewal-reminder-ending-intro = A sua subscrição { $plan } termina a { $date }. Contacte-nos para a manter.
renewal-reminder-renews-on = Renova-se a
renewal-reminder-ends-on = Termina a
renewal-reminder-next-term-ends = Fim do próximo período
renewal-reminder-price-change = Alteração de preço
# $percent = the uplift, as a decimal.
renewal-reminder-uplift = +{ $percent } %
renewal-reminder-opt-out-by = Cancelamento possível até

## Períodos experimentais (tipos trial_ending, trial_started, trial_ended). $plan e $next são nomes de planos, $date uma data por extenso
## (o fim de um período experimental: o dia em que a faturação começa), $amount um montante formatado, $interval p. ex. "por mês".
trial-ending-subject = O seu período experimental da { $company } termina a { $date }
trial-ending-heading = O seu período experimental termina em breve
trial-ending-charged-intro = O seu período experimental do { $plan } termina a { $date }. Depois, serão cobrados { $amount } no seu método de pagamento registado.
trial-ending-charged-intro-no-amount = O seu período experimental do { $plan } termina a { $date }. Depois, a faturação começa no seu método de pagamento registado.
trial-ending-invoiced-intro = O seu período experimental do { $plan } termina a { $date }. Depois, a sua primeira fatura, de { $amount }, será emitida com as suas condições de pagamento habituais.
trial-ending-invoiced-intro-no-amount = O seu período experimental do { $plan } termina a { $date }. Depois, a faturação começa, com as suas condições de pagamento habituais.
trial-ending-ends-intro = O seu período experimental do { $plan } termina a { $date }, e a sua subscrição termina com ele. Nada será cobrado.
trial-ending-switches-intro = O seu período experimental do { $plan } termina a { $date }. Depois, a sua subscrição passa para o plano { $next }.
trial-ending-no-method-heading = Adicione um método de pagamento para manter a sua subscrição
trial-ending-no-method-intro = O seu período experimental do { $plan } termina a { $date } e não tem nenhum método de pagamento registado.
trial-ending-no-method-await = Sem um, a sua subscrição fica suspensa até a primeira fatura ser paga.
trial-ending-no-method-cancel = Sem um, a sua subscrição termina a { $date }.
trial-ending-no-method-switch = Sem um, a sua subscrição passa para o plano { $next } a { $date }.
trial-ending-no-method-ask = Adicione um antes de { $date } para continuar no { $plan }.
trial-manage-before = Pode alterar ou cancelar a sua subscrição no seu portal de faturação antes de { $date }.
trial-first-payment = Primeiro pagamento
trial-first-invoice = Primeira fatura
trial-charged-on = Cobrado a { $date }
trial-invoiced-on = Faturado a { $date }
trial-plan = Plano
trial-starts-on = Início do período experimental
trial-ends-on = Fim do período experimental
trial-ended-on = Período experimental terminado a
trial-next-plan = Plano seguinte
trial-started-subject = O seu período experimental da { $company } começou
trial-started-heading = O seu período experimental começou
trial-started-intro = O seu período experimental do { $plan } termina a { $date }. Depois, serão cobrados { $amount } { $interval } no seu método de pagamento registado até cancelar.
trial-started-intro-no-amount = O seu período experimental do { $plan } termina a { $date }. Depois, a faturação começa no seu método de pagamento registado até cancelar.
trial-after-trial = Após o período experimental
trial-charged-from = { $interval } a partir de { $date }
trial-per-month = por mês
trial-per-quarter = a cada 3 meses
trial-per-half-year = a cada 6 meses
trial-per-year = por ano
trial-ended-subject = O seu período experimental da { $company } terminou
trial-ended-heading = O seu período experimental terminou
trial-ended-cancelled-intro = O seu período experimental do { $plan } terminou a { $date }, e a sua subscrição terminou com ele. Nada foi cobrado.
trial-ended-switched-intro = O seu período experimental terminou a { $date }. A sua subscrição está agora no plano { $plan }.
trial-ended-awaiting-payment-intro = O seu período experimental do { $plan } terminou a { $date }. Adicione um método de pagamento e pague a sua primeira fatura para continuar a sua subscrição.
manage-subscription = Gerir subscrição
view-plans = Ver planos
## Price change notice (kind price_change_notice). $plan is the plan name, $date a long localized date.
price-change-notice-subject = Os seus preços na { $company } mudam a { $date }
price-change-notice-heading = Os seus preços vão mudar
price-change-notice-intro = A partir de { $date }, a sua subscrição { $plan } passa a ser faturada aos novos preços.
price-change-notice-caption = Com base na sua utilização recente, por mês, sem impostos
price-change-notice-caption-recurring = Encargos recorrentes por mês, após descontos, sem impostos. A utilização é faturada à medida que é usada.
price-change-notice-caption-quarter = Encargos recorrentes por trimestre, após descontos, sem impostos. A utilização é faturada à medida que é usada.
price-change-notice-caption-half-year = Encargos recorrentes por semestre, após descontos, sem impostos. A utilização é faturada à medida que é usada.
price-change-notice-caption-year = Encargos recorrentes por ano, após descontos, sem impostos. A utilização é faturada à medida que é usada.
price-change-notice-per-unit = { $name } (por unidade)
price-change-notice-today = Hoje
price-change-notice-from = A partir de { $date }
price-change-notice-questions = Tem dúvidas? Responda a este e-mail e teremos todo o gosto em ajudar.
price-change-notice-billing = Faturação
price-change-notice-billing-change = { $to }, em vez de { $from }
price-change-notice-period-month = mensal
price-change-notice-period-quarter = trimestral
price-change-notice-period-half-year = semestral
price-change-notice-period-year = anual
## Rollout review (to an account owner). $rollout is the rollout's name, $count the accounts to review.
rollout-review-subject = { $count ->
    [one] Uma das suas contas a rever em { $rollout }
   *[other] { $count } das suas contas a rever em { $rollout }
}
rollout-review-rollout = Implementação
rollout-review-accounts = Contas a rever
rollout-review-intro = Foi agendada uma alteração de preços. Aceite, ajuste ou mantenha cada uma das suas contas: nenhuma muda antes da sua decisão.
rollout-review-cta = Rever as minhas contas
rollout-review-due = Decidir até
rollout-review-intro-keep = Foi agendada uma alteração de preço. Aceite, ajuste ou mantenha cada uma das suas contas até { $date }: as que não forem decididas até lá ficam como estão.
rollout-review-intro-accept = Foi agendada uma alteração de preço. Aceite, ajuste ou mantenha cada uma das suas contas até { $date }: as que não forem decididas até lá mudam conforme proposto.
rollout-review-reminder-subject = { $count ->
    [one] Uma conta ainda por rever em { $rollout } até { $date }
   *[other] { $count } contas ainda por rever em { $rollout } até { $date }
}
price-change-withdrawn-subject = A alteração de preço da { $company } em { $date } foi cancelada
price-change-withdrawn-heading = Os seus preços mantêm-se
price-change-withdrawn-intro = A alteração de preço anunciada para { $date } na sua subscrição { $plan } não vai acontecer. Mantém os seus preços atuais.
price-change-withdrawn-caption = A sua subscrição
price-change-withdrawn-plan = Plano
price-change-withdrawn-prices = Preços
price-change-withdrawn-unchanged = Inalterados
