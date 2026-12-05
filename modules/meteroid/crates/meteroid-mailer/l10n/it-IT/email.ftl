# Email ai clienti — testi fissi e contenuto predefinito dei solleciti.
# $company = nome commerciale dell'entità, $number = numero del documento, $amount = importo formattato, $legal_name = ragione sociale dell'entità.

## Invoice ready (kind invoice_ready)
invoice-ready-subject = La Sua fattura { $company } è disponibile
invoice-ready-heading = La Sua fattura è disponibile

## Receipt (kind invoice_paid)
invoice-paid-subject = La Sua ricevuta { $company }
invoice-paid-heading = Grazie per il Suo pagamento!

## Quote (kind quote_ready)
quote-ready-subject = Preventivo { $number } da { $company }
quote-ready-heading = Ha ricevuto un preventivo

## Quote signature code (one-time code before signing)
quote-signature-code-subject = Il tuo codice per firmare il preventivo { $number }
quote-signature-code-heading = Il tuo codice di firma
quote-signature-code-intro = Inserisci questo codice per firmare il preventivo { $number } da { $company }. Scade tra { $minutes } minuti.
quote-signature-code-ignore = Se non hai provato a firmare questo preventivo, ignora questa email.

## Quote discussion (a message or a change request)
quote-message-subject = Nuovo messaggio sul preventivo { $number }
quote-changes-requested-subject = Modifiche richieste al preventivo { $number }
quote-message-heading = { $author } ha inviato un messaggio sul preventivo { $number }
quote-changes-requested-heading = { $author } chiede modifiche al preventivo { $number }
view-quote = Visualizza preventivo
quote-customer = Cliente

## Quote accepted (kind quote_accepted), and its outcome to the team
quote-accepted-subject = Il preventivo { $number } di { $company } è accettato
quote-accepted-heading = Il tuo preventivo è accettato
quote-seller = Da
quote-accepted-on = Accettato il
view-signed-quote = Visualizza preventivo firmato
quote-outcome-accepted-subject = { $customer } ha accettato il preventivo { $number }
quote-outcome-declined-subject = { $customer } ha rifiutato il preventivo { $number }

## Credit note (kind credit_note_issued)
credit-note-issued-subject = La Sua nota di credito { $number } da { $company }
credit-note-issued-heading = È stata emessa una nota di credito

## Payment failed (kind payment_failed)
payment-failed-subject = Impossibile elaborare il pagamento della fattura { $number }
payment-failed-heading = Non è stato possibile elaborare il Suo pagamento
payment-failed-intro = La preghiamo di verificare il metodo di pagamento e di riprovare tramite il link qui sotto.

## Authentication required (kind authentication_required, 3-D Secure)
authentication-required-subject = Confermi il pagamento della fattura { $number }
authentication-required-heading = La Sua banca richiede la conferma di questo pagamento
authentication-required-intro = La Sua banca richiede una conferma prima di addebitare { $amount }. Bastano pochi secondi.

## Metodo di pagamento (tipo payment_method_requested: la fatturazione è passata a un altro fornitore)
payment-method-requested-subject = Azione richiesta: aggiunga un metodo di pagamento per il Suo abbonamento { $company }
payment-method-requested-heading = Aggiunga un metodo di pagamento per mantenere il Suo abbonamento
payment-method-requested-intro = { $company } ora fattura direttamente il Suo abbonamento invece di { $provider }. Il Suo piano e il prezzo restano invariati.
payment-method-requested-by = Aggiunga un metodo di pagamento entro il { $date } affinché il prossimo pagamento vada a buon fine.
payment-method-requested-anytime = Aggiunga un metodo di pagamento affinché il prossimo pagamento vada a buon fine.
payment-method-requested-hedge = Se ne ha già aggiunto uno, può ignorare questa e-mail.
payment-method-requested-heading-by = Aggiungi un metodo di pagamento entro il { $date }
payment-method-moving-intro = { $company } sposta la fatturazione del tuo abbonamento da { $provider } direttamente a { $company } il { $date }. Il tuo piano e il tuo prezzo restano invariati.
payment-method-moving-kept-cards = { $provider } non può trasferire le carte salvate, quindi ti chiediamo di aggiungerne una. Le tue fatture arriveranno da { $company }, che calcola anche l'imposta.
payment-method-moving-no-reuse = Non possiamo riutilizzare la carta salvata su { $provider }, quindi ti chiediamo di confermarne una.
payment-method-moving-paypal = { $provider } non può trasferire i pagamenti PayPal, quindi ti chiediamo di aggiungere un metodo di pagamento.
payment-method-moving-invoice = Oggi paghi tramite fattura. Aggiungi un metodo di pagamento perché i pagamenti vengano addebitati automaticamente.
payment-method-link-hedge = Questo link ti dà accesso al portale di fatturazione di { $company }. Se è scaduto, puoi richiederne uno nuovo dalla pagina. Se hai già aggiunto un metodo di pagamento, puoi ignorare questa email.
payment-method-stop = Non ricevere più questi promemoria
add-payment-method = Aggiungi un metodo di pagamento

## Summary box labels (no trailing colon: shown as a label/value table)
invoice-number = Numero fattura
invoice-date = Data di emissione
amount-due = Importo dovuto
amount-paid = Importo pagato
amount-carried = Riportato
credit-note-number = Numero nota di credito
amount-credited = Importo accreditato
quote-number = Numero preventivo
valid-until = Valido fino al
# $date = a long localized date, under the headline amount.
due-on = Scade il { $date }
collected-with-next-invoice = Addebitato con la sua prossima fattura

## Status badges, next to the headline amount
status-paid = Pagato
status-payment-failed = Pagamento non riuscito
status-action-required = Azione richiesta

## Summary headline ($plan = plan name; the plain line when the invoice has none)
invoice-ready-plan-period = Questa fattura copre il Suo abbonamento { $plan } dal { $start } al { $end }.
invoice-ready-plan = Questa fattura riguarda il Suo abbonamento { $plan }.
invoice-paid-plan-period = Questo pagamento copre il Suo abbonamento { $plan } dal { $start } al { $end }.
invoice-paid-plan = Questo pagamento riguarda il Suo abbonamento { $plan }.

## Buttons
view-and-pay = Visualizza e paga
view-invoice = Visualizza fattura
pay-invoice = Paga la fattura
confirm-payment = Conferma il pagamento
update-payment-method = Aggiorna il metodo di pagamento e paga
view-credit-note = Visualizza la nota di credito
view-and-sign-quote = Visualizza e firma il preventivo

## Layout
already-paid-disregard = Se ha già effettuato il pagamento, La preghiamo di ignorare questa email.
powered-by = Powered by Meteroid
test-mode-notice = Modalità test: inviata da un ambiente non di produzione.

## Seeded default reminder sequence: steps -3 / 0 / +7 / +14, copied into payment_reminder_step.content.
reminder-default-before-subject = La fattura { "{{invoice_number}}" } scade il { "{{due_date}}" }
reminder-default-before-body =
    Gentile { "{{customer_name}}" },

    Le ricordiamo che la fattura { "{{invoice_number}}" } di { "{{amount_due}}" } scade il { "{{due_date}}" }.

reminder-default-due-subject = La fattura { "{{invoice_number}}" } scade oggi
reminder-default-due-body =
    Gentile { "{{customer_name}}" },

    la fattura { "{{invoice_number}}" } di { "{{amount_due}}" } scade oggi. Se ha già effettuato il pagamento, La ringraziamo e La preghiamo di ignorare questa email.

reminder-default-overdue-subject = La fattura { "{{invoice_number}}" } è scaduta da { "{{days_overdue}}" } giorni
reminder-default-overdue-body =
    Gentile { "{{customer_name}}" },

    non abbiamo ricevuto il pagamento della fattura { "{{invoice_number}}" } ({ "{{amount_due}}" }), scaduta il { "{{due_date}}" }.

reminder-default-final-subject = Ultimo sollecito: fattura { "{{invoice_number}}" }
reminder-default-final-body =
    Gentile { "{{customer_name}}" },

    la fattura { "{{invoice_number}}" } è ormai scaduta da { "{{days_overdue}}" } giorni. La preghiamo di saldare { "{{amount_due}}" } entro 7 giorni per evitare qualsiasi interruzione del servizio.

## Saldo prepagato (tipi wallet_balance_low, auto_top_up_failed). $threshold e $amount sono importi formattati.
wallet-balance-low-subject = Il Suo saldo prepagato { $company } è basso
wallet-balance-low-heading = Il Suo saldo prepagato è basso
wallet-balance-low-intro = Il Suo saldo disponibile è inferiore a { $threshold }. Aggiunga credito per continuare a coprire i Suoi consumi.
auto-top-up-failed-subject = Non è stato possibile addebitare la Sua ricarica automatica { $company }
auto-top-up-failed-heading = Non è stato possibile addebitare la Sua ricarica automatica
auto-top-up-failed-intro = Non siamo riusciti ad addebitare { $amount } per ricaricare il Suo saldo. Ricarichi il saldo manualmente e verifichi il metodo di pagamento.
auto-top-up-suspended-subject = Le ricariche automatiche del Suo saldo { $company } sono sospese
auto-top-up-suspended-heading = Le ricariche automatiche sono sospese
auto-top-up-suspended-intro = La Sua ricarica automatica di { $amount } è sospesa a seguito di un problema di pagamento. Verifichi il metodo di pagamento e le impostazioni di ricarica per riattivarla.
wallet-balance-low-intro-contact = Il Suo saldo disponibile è inferiore a { $threshold }. Contatti { $company } per aggiungere credito.
auto-top-up-failed-intro-contact = Non siamo riusciti ad addebitare { $amount } per ricaricare il Suo saldo. Verifichi il metodo di pagamento o contatti { $company } per aggiungere credito.
auto-top-up-suspended-intro-contact = La Sua ricarica automatica di { $amount } è sospesa a seguito di un problema di pagamento. Contatti { $company } per riattivarla.
auto-top-up-reversed-intro = Le ricariche automatiche sono sospese perché { $amount } di un pagamento di ricarica sono stati rimborsati o contestati. Verifichi il metodo di pagamento e le impostazioni di ricarica per riattivarle.
auto-top-up-reversed-intro-contact = Le ricariche automatiche sono sospese perché { $amount } di un pagamento di ricarica sono stati rimborsati o contestati. Contatti { $company } per riattivarle.
available-balance = Saldo disponibile
alert-threshold = Soglia di avviso
top-up-amount = Importo della ricarica
reversed-payment-amount = Rimborsato o contestato
status-low-balance = Saldo basso
status-paused = Sospesa

## Limite di spesa (tipi spend_limit_threshold, spend_limit_reached). $level è una percentuale, $limit un importo formattato, $date una data estesa.
spend-limit-threshold-subject = I tuoi costi di utilizzo presso { $company } hanno raggiunto il { $level } del tuo limite di spesa
spend-limit-threshold-heading = I tuoi costi di utilizzo hanno raggiunto il { $level } del tuo limite di spesa
spend-limit-threshold-intro = I tuoi costi di utilizzo in questo periodo di fatturazione hanno raggiunto il { $level } del tuo limite di spesa di { $limit }, incluso l'utilizzo non ancora fatturato.
spend-limit-reached-subject = I tuoi costi di utilizzo presso { $company } hanno raggiunto il tuo limite di spesa
spend-limit-reached-heading = I tuoi costi di utilizzo hanno raggiunto il tuo limite di spesa
spend-limit-reached-intro = I tuoi costi di utilizzo in questo periodo di fatturazione hanno raggiunto il tuo limite di spesa di { $limit }, incluso l'utilizzo non ancora fatturato.
spend-limit-notify-only = Questo limite invia solo avvisi: il tuo utilizzo continua oltre.
spend-limit-stops-ahead = Al raggiungimento di questo limite, il tuo utilizzo si interrompe fino al { $date } o finché il limite non viene aumentato.
spend-limit-stops-now = Il tuo utilizzo è interrotto fino al { $date } o finché il limite non viene aumentato.
spend-limit-stops-ahead-open = Al raggiungimento di questo limite, il tuo utilizzo si interrompe finché il limite non viene aumentato.
spend-limit-stops-now-open = Il tuo utilizzo è interrotto finché il limite non viene aumentato.
spend-limit-spend = Costi di utilizzo del periodo
spend-limit-amount = Limite di spesa
spend-limit-resets = Si azzera il
notification-level = Livello di notifica
period-start = Inizio del periodo
period-end = Fine del periodo
status-spend-limit-alert = Avviso limite di spesa
status-spend-limit-reached = Limite di spesa raggiunto

## Disdetta (tipo subscription_cancelled). $plan è il nome del piano.
subscription-cancelled-subject = La disdetta del Suo abbonamento { $company } è confermata
subscription-cancelled-heading = Disdetta confermata
subscription-cancelled-intro = Il Suo abbonamento { $plan } resta attivo fino all'ultimo giorno di servizio indicato qui sotto.
cancellation-received = Disdetta ricevuta il
# $date = una data estesa localizzata, $time = HH:MM in UTC.
cancellation-received-at = { $date } alle { $time } UTC
last-day-of-service = Ultimo giorno di servizio

feature-request-subject = Aggiornamento sulla Sua richiesta a { $company }
feature-request-accepted-heading = La Sua richiesta è stata accettata
feature-request-declined-heading = Aggiornamento sulla Sua richiesta
feature-request-features = Richiesto
feature-request-status = Stato
feature-request-status-accepted = Accettata
feature-request-status-declined = Rifiutata

## Carta in scadenza (tipo payment_method_expiring). $method ad es. "Visa •••• 4242", $date una data estesa localizzata.
payment-method-expiring-subject = Il tuo metodo di pagamento per { $company } scade a breve
payment-method-expiring-heading = La tua carta scade a breve
payment-method-expiring-intro = La tua { $method } scade il { $date }. Aggiornala perché il tuo abbonamento continui a rinnovarsi senza interruzioni.
payment-method-label = Metodo di pagamento
payment-method-expires = Scadenza
update-card = Aggiorna il metodo di pagamento

## Renewal reminder (kind renewal_reminder). $plan is the plan name, $date a long localized date.
renewal-reminder-renewing-subject = Il tuo abbonamento { $company } si rinnova a breve
renewal-reminder-renewing-heading = Il tuo abbonamento si rinnova a breve
renewal-reminder-renewing-intro = Il tuo abbonamento { $plan } si rinnova automaticamente il { $date }.
renewal-reminder-ending-subject = Il tuo abbonamento { $company } termina a breve
renewal-reminder-ending-heading = Il tuo abbonamento termina a breve
renewal-reminder-ending-intro = Il tuo abbonamento { $plan } termina il { $date }. Contattaci per mantenerlo attivo.
renewal-reminder-renews-on = Si rinnova il
renewal-reminder-ends-on = Termina il
renewal-reminder-next-term-ends = Fine del prossimo periodo
renewal-reminder-price-change = Variazione di prezzo
# $percent = the uplift, as a decimal.
renewal-reminder-uplift = +{ $percent } %
renewal-reminder-opt-out-by = Disdetta possibile fino al

## Prove (tipi trial_ending, trial_started, trial_ended). $plan e $next sono nomi di piani, $date una data estesa
## (la fine di una prova: il giorno in cui inizia la fatturazione), $amount un importo formattato, $interval ad es. «al mese».
trial-ending-subject = La tua prova di { $company } termina il { $date }
trial-ending-heading = La tua prova sta per terminare
trial-ending-charged-intro = La tua prova di { $plan } termina il { $date }. Verranno poi addebitati { $amount } sul metodo di pagamento registrato.
trial-ending-charged-intro-no-amount = La tua prova di { $plan } termina il { $date }. La fatturazione inizierà poi sul metodo di pagamento registrato.
trial-ending-invoiced-intro = La tua prova di { $plan } termina il { $date }. Verrà poi emessa la tua prima fattura, di { $amount }, con i tuoi consueti termini di pagamento.
trial-ending-invoiced-intro-no-amount = La tua prova di { $plan } termina il { $date }. La fatturazione inizierà poi, con i tuoi consueti termini di pagamento.
trial-ending-ends-intro = La tua prova di { $plan } termina il { $date } e il tuo abbonamento termina con essa. Non verrà addebitato nulla.
trial-ending-switches-intro = La tua prova di { $plan } termina il { $date }. Il tuo abbonamento passerà poi al piano { $next }.
trial-ending-no-method-heading = Aggiungi un metodo di pagamento per mantenere il tuo abbonamento
trial-ending-no-method-intro = La tua prova di { $plan } termina il { $date } e non è registrato alcun metodo di pagamento.
trial-ending-no-method-await = Senza un metodo di pagamento, il tuo abbonamento resterà sospeso finché la prima fattura non sarà pagata.
trial-ending-no-method-cancel = Senza un metodo di pagamento, il tuo abbonamento termina il { $date }.
trial-ending-no-method-switch = Senza un metodo di pagamento, il tuo abbonamento passa al piano { $next } il { $date }.
trial-ending-no-method-ask = Aggiungine uno prima del { $date } per continuare con { $plan }.
trial-manage-before = Puoi modificare o disdire il tuo abbonamento dal portale di fatturazione prima del { $date }.
trial-first-payment = Primo pagamento
trial-first-invoice = Prima fattura
trial-charged-on = Addebito il { $date }
trial-invoiced-on = Fatturato il { $date }
trial-plan = Piano
trial-starts-on = Inizio della prova
trial-ends-on = Fine della prova
trial-ended-on = Prova terminata il
trial-next-plan = Piano successivo
trial-started-subject = La tua prova di { $company } è iniziata
trial-started-heading = La tua prova è iniziata
trial-started-intro = La tua prova di { $plan } termina il { $date }. Verranno poi addebitati { $amount } { $interval } sul metodo di pagamento registrato fino alla disdetta.
trial-started-intro-no-amount = La tua prova di { $plan } termina il { $date }. La fatturazione inizierà poi sul metodo di pagamento registrato fino alla disdetta.
trial-after-trial = Dopo la prova
trial-charged-from = { $interval } dal { $date }
trial-per-month = al mese
trial-per-quarter = ogni 3 mesi
trial-per-half-year = ogni 6 mesi
trial-per-year = all'anno
trial-ended-subject = La tua prova di { $company } è terminata
trial-ended-heading = La tua prova è terminata
trial-ended-cancelled-intro = La tua prova di { $plan } è terminata il { $date } e il tuo abbonamento è terminato con essa. Non è stato addebitato nulla.
trial-ended-switched-intro = La tua prova è terminata il { $date }. Il tuo abbonamento è ora sul piano { $plan }.
trial-ended-awaiting-payment-intro = La tua prova di { $plan } è terminata il { $date }. Aggiungi un metodo di pagamento e paga la tua prima fattura per continuare l'abbonamento.
manage-subscription = Gestisci l'abbonamento
view-plans = Vedi i piani
## Price change notice (kind price_change_notice). $plan is the plan name, $date a long localized date.
price-change-notice-subject = I prezzi di { $company } cambiano il { $date }
price-change-notice-heading = I tuoi prezzi stanno cambiando
price-change-notice-intro = Dal { $date } il tuo abbonamento { $plan } verrà fatturato ai nuovi prezzi.
price-change-notice-caption = In base al tuo utilizzo recente, al mese, tasse escluse
price-change-notice-caption-recurring = Costi ricorrenti al mese, al netto degli sconti, tasse escluse. L'utilizzo è fatturato a consumo.
price-change-notice-caption-quarter = Costi ricorrenti a trimestre, al netto degli sconti, tasse escluse. L'utilizzo è fatturato a consumo.
price-change-notice-caption-half-year = Costi ricorrenti a semestre, al netto degli sconti, tasse escluse. L'utilizzo è fatturato a consumo.
price-change-notice-caption-year = Costi ricorrenti all'anno, al netto degli sconti, tasse escluse. L'utilizzo è fatturato a consumo.
price-change-notice-per-unit = { $name } (per unità)
price-change-notice-today = Oggi
price-change-notice-from = Dal { $date }
price-change-notice-questions = Hai domande? Rispondi a questa email e ti aiuteremo.
price-change-notice-billing = Fatturazione
price-change-notice-billing-change = { $to }, invece di { $from }
price-change-notice-period-month = mensile
price-change-notice-period-quarter = trimestrale
price-change-notice-period-half-year = semestrale
price-change-notice-period-year = annuale
## Rollout review (to an account owner). $rollout is the rollout's name, $count the accounts to review.
rollout-review-subject = { $count ->
    [one] Uno dei tuoi account da esaminare in { $rollout }
   *[other] { $count } dei tuoi account da esaminare in { $rollout }
}
rollout-review-rollout = Rollout
rollout-review-accounts = Account da esaminare
rollout-review-intro = È stata pianificata una modifica dei prezzi. Accetta, modifica o mantieni ciascuno dei tuoi account: nessuno cambia prima della tua decisione.
rollout-review-cta = Esamina i miei account
rollout-review-due = Decidi entro il
rollout-review-intro-keep = È stata programmata una variazione di prezzo. Accetta, modifica o mantieni ciascuno dei tuoi account entro il { $date }: quelli senza decisione a quella data restano invariati.
rollout-review-intro-accept = È stata programmata una variazione di prezzo. Accetta, modifica o mantieni ciascuno dei tuoi account entro il { $date }: quelli senza decisione a quella data cambiano come proposto.
rollout-review-reminder-subject = { $count ->
    [one] Un account ancora da esaminare in { $rollout } entro il { $date }
   *[other] { $count } account ancora da esaminare in { $rollout } entro il { $date }
}
price-change-withdrawn-subject = La variazione di prezzo di { $company } del { $date } è annullata
price-change-withdrawn-heading = I tuoi prezzi non cambiano
price-change-withdrawn-intro = La variazione di prezzo annunciata per il { $date } sul tuo abbonamento { $plan } non avverrà. Mantieni i tuoi prezzi attuali.
price-change-withdrawn-caption = Il tuo abbonamento
price-change-withdrawn-plan = Piano
price-change-withdrawn-prices = Prezzi
price-change-withdrawn-unchanged = Invariati
