# Customer emails — fixed strings and the seeded default reminder copy.
# $company = entity brand name, $number = document number, $amount = formatted money, $legal_name = entity legal name.

## Invoice ready
invoice-ready-subject = Din faktura från { $company } är klar
invoice-ready-heading = Din faktura är klar

## Receipt
invoice-paid-subject = Ditt kvitto från { $company }
invoice-paid-heading = Tack för din betalning!

## Quote
quote-ready-subject = Offert { $number } från { $company }
quote-ready-heading = Du har fått en offert

## Quote signature code
quote-signature-code-subject = Din kod för att signera offert { $number }
quote-signature-code-heading = Din signeringskod
quote-signature-code-intro = Ange den här koden för att signera offert { $number } från { $company }. Koden är giltig i { $minutes } minuter.
quote-signature-code-ignore = Om du inte försökte signera offerten kan du bortse från det här mejlet.

## Quote discussion
quote-message-subject = Nytt meddelande om offert { $number }
quote-changes-requested-subject = Begäran om ändringar i offert { $number }
quote-message-heading = { $author } har skickat ett meddelande om offert { $number }
quote-changes-requested-heading = { $author } har begärt ändringar i offert { $number }
view-quote = Visa offert
quote-customer = Kund

## Quote accepted
quote-accepted-subject = Offert { $number } från { $company } har godkänts
quote-accepted-heading = Din offert har godkänts
quote-seller = Från
quote-accepted-on = Godkänd den
view-signed-quote = Visa signerad offert
quote-outcome-accepted-subject = { $customer } har godkänt offert { $number }
quote-outcome-declined-subject = { $customer } har avböjt offert { $number }

## Credit note
credit-note-issued-subject = Din kreditnota { $number } från { $company }
credit-note-issued-heading = En kreditnota har utfärdats

## Payment failed
payment-failed-subject = Det gick inte att betala faktura { $number }
payment-failed-heading = Din betalning kunde inte genomföras
payment-failed-intro = Kontrollera din betalningsmetod och försök igen via länken nedan.

## Authentication required
authentication-required-subject = Bekräfta din betalning för faktura { $number }
authentication-required-heading = Din bank behöver din bekräftelse för att genomföra betalningen
authentication-required-intro = Din bank behöver ditt godkännande innan { $amount } kan dras. Det tar bara några sekunder.

## Payment method
payment-method-requested-subject = Lägg till en betalningsmetod för ditt abonnemang hos { $company }
payment-method-requested-heading = Lägg till en betalningsmetod för att behålla ditt abonnemang
payment-method-requested-intro = { $company } fakturerar nu ditt abonnemang direkt i stället för via { $provider }. Ditt abonnemang och pris är oförändrade.
payment-method-requested-by = Lägg till en betalningsmetod före { $date } så att nästa betalning kan genomföras.
payment-method-requested-anytime = Lägg till en betalningsmetod så att nästa betalning kan genomföras.
payment-method-requested-hedge = Om du redan har lagt till en betalningsmetod kan du bortse från det här mejlet.
payment-method-requested-heading-by = Lägg till en betalningsmetod före { $date }
payment-method-moving-intro = Den { $date } tar { $company } över faktureringen för ditt abonnemang från { $provider }. Därefter faktureras du direkt av { $company }. Ditt abonnemang och pris är oförändrade.
payment-method-moving-kept-cards = { $provider } kan inte överföra sparade kort. Därför behöver du lägga till ett kort. Dina fakturor kommer från { $company }, som också beräknar skatten.
payment-method-moving-no-reuse = Vi kan inte använda kortet som finns sparat hos { $provider }. Därför behöver du bekräfta ett kort.
payment-method-moving-paypal = { $provider } kan inte överföra PayPal-betalningar. Därför behöver du lägga till en betalningsmetod.
payment-method-moving-invoice = Du betalar med faktura i dag. Lägg till en betalningsmetod så att betalningarna kan dras automatiskt.
payment-method-link-hedge = Via den här länken loggar du in i faktureringsportalen för { $company }. Om länken har gått ut kan du begära en ny på sidan. Om du redan har lagt till en betalningsmetod kan du bortse från det här mejlet.
payment-method-stop = Sluta få de här påminnelserna
add-payment-method = Lägg till betalningsmetod

## Summary box labels
invoice-number = Fakturanummer
invoice-date = Fakturadatum
amount-due = Belopp att betala
amount-paid = Betalt belopp
amount-carried = Överfört belopp
credit-note-number = Kreditnotans nummer
amount-credited = Krediterat belopp
quote-number = Offertnummer
valid-until = Giltig till och med
due-on = Förfaller den { $date }
collected-with-next-invoice = Dras med nästa faktura

## Status badges
status-paid = Betald
status-payment-failed = Betalningen misslyckades
status-action-required = Åtgärd krävs

## Summary headline
invoice-ready-plan-period = Fakturan gäller ditt abonnemang { $plan } från { $start } till { $end }.
invoice-ready-plan = Fakturan gäller ditt abonnemang { $plan }.
invoice-paid-plan-period = Betalningen gäller ditt abonnemang { $plan } från { $start } till { $end }.
invoice-paid-plan = Betalningen gäller ditt abonnemang { $plan }.

## Buttons
view-and-pay = Visa och betala
view-invoice = Visa faktura
pay-invoice = Betala faktura
confirm-payment = Bekräfta betalning
update-payment-method = Uppdatera betalningsmetod och betala
view-credit-note = Visa kreditnota
view-and-sign-quote = Visa och signera offert

## Layout
already-paid-disregard = Om du redan har betalat kan du bortse från det här mejlet.
powered-by = Tillhandahålls av Meteroid
test-mode-notice = Testläge: mejlet skickades från en miljö som inte används i produktion.

## Seeded default reminder sequence
reminder-default-before-subject = Faktura { "{{invoice_number}}" } förfaller den { "{{due_date}}" }
reminder-default-before-body =
    Hej { "{{customer_name}}" },

    En påminnelse om att faktura { "{{invoice_number}}" } på { "{{amount_due}}" } förfaller den { "{{due_date}}" }.

reminder-default-due-subject = Faktura { "{{invoice_number}}" } förfaller i dag
reminder-default-due-body =
    Hej { "{{customer_name}}" },

    Faktura { "{{invoice_number}}" } på { "{{amount_due}}" } förfaller i dag. Om du redan har betalat tackar vi för betalningen. Du kan då bortse från det här mejlet.

reminder-default-overdue-subject = Faktura { "{{invoice_number}}" } är { "{{days_overdue}}" } dagar försenad
reminder-default-overdue-body =
    Hej { "{{customer_name}}" },

    Vi har ännu inte fått någon betalning för faktura { "{{invoice_number}}" } ({ "{{amount_due}}" }), som förföll den { "{{due_date}}" }.

reminder-default-final-subject = Sista påminnelsen om faktura { "{{invoice_number}}" }
reminder-default-final-body =
    Hej { "{{customer_name}}" },

    Faktura { "{{invoice_number}}" } är nu { "{{days_overdue}}" } dagar försenad. Betala { "{{amount_due}}" } inom 7 dagar för att undvika avbrott i tjänsten.

## Prepaid balance
wallet-balance-low-subject = Ditt förbetalda saldo hos { $company } börjar ta slut
wallet-balance-low-heading = Ditt förbetalda saldo börjar ta slut
wallet-balance-low-intro = Ditt tillgängliga saldo är lägre än { $threshold }. Fyll på saldot så att det täcker din fortsatta användning.
auto-top-up-failed-subject = Betalningen för automatisk påfyllning hos { $company } misslyckades
auto-top-up-failed-heading = Betalningen för den automatiska påfyllningen misslyckades
auto-top-up-failed-intro = Vi kunde inte dra { $amount } för att fylla på ditt saldo. Fyll på saldot manuellt och kontrollera din betalningsmetod.
auto-top-up-suspended-subject = Automatiska påfyllningar av ditt saldo hos { $company } har pausats
auto-top-up-suspended-heading = Automatiska påfyllningar har pausats
auto-top-up-suspended-intro = Din automatiska påfyllning på { $amount } har pausats på grund av ett betalningsproblem. Kontrollera betalningsmetoden och påfyllningsinställningarna för att återuppta påfyllningarna.
wallet-balance-low-intro-contact = Ditt tillgängliga saldo är lägre än { $threshold }. Kontakta { $company } för att fylla på saldot.
auto-top-up-failed-intro-contact = Vi kunde inte dra { $amount } för att fylla på ditt saldo. Kontrollera din betalningsmetod eller kontakta { $company } för att fylla på saldot.
auto-top-up-suspended-intro-contact = Din automatiska påfyllning på { $amount } har pausats på grund av ett betalningsproblem. Kontakta { $company } för att återuppta påfyllningarna.
auto-top-up-reversed-intro = Automatiska påfyllningar har pausats eftersom { $amount } av en påfyllningsbetalning återbetalades eller bestreds. Kontrollera betalningsmetoden och påfyllningsinställningarna för att återuppta påfyllningarna.
auto-top-up-reversed-intro-contact = Automatiska påfyllningar har pausats eftersom { $amount } av en påfyllningsbetalning återbetalades eller bestreds. Kontakta { $company } för att återuppta påfyllningarna.
available-balance = Tillgängligt saldo
alert-threshold = Varningsgräns
top-up-amount = Påfyllningsbelopp
reversed-payment-amount = Återbetalat eller bestridet belopp
status-low-balance = Lågt saldo
status-paused = Pausad

## Spend limit
spend-limit-threshold-subject = Dina användningskostnader hos { $company } har nått { $level } av din kostnadsgräns
spend-limit-threshold-heading = Dina användningskostnader har nått { $level } av din kostnadsgräns
spend-limit-threshold-intro = Under den här faktureringsperioden har dina användningskostnader nått { $level } av kostnadsgränsen på { $limit }. Det inkluderar användning som ännu inte har fakturerats.
spend-limit-reached-subject = Dina användningskostnader hos { $company } har nått din kostnadsgräns
spend-limit-reached-heading = Dina användningskostnader har nått din kostnadsgräns
spend-limit-reached-intro = Under den här faktureringsperioden har dina användningskostnader nått kostnadsgränsen på { $limit }. Det inkluderar användning som ännu inte har fakturerats.
spend-limit-notify-only = Gränsen används bara för aviseringar. Du kan fortsätta använda tjänsten efter att den har nåtts.
spend-limit-stops-ahead = När gränsen nås kan du inte använda tjänsten förrän den { $date } eller tills gränsen höjs.
spend-limit-stops-now = Du kan inte använda tjänsten förrän den { $date } eller tills gränsen höjs.
spend-limit-stops-ahead-open = När gränsen nås kan du inte använda tjänsten förrän gränsen höjs.
spend-limit-stops-now-open = Du kan inte använda tjänsten förrän gränsen höjs.
spend-limit-spend = Användningskostnader den här perioden
spend-limit-amount = Kostnadsgräns
spend-limit-resets = Återställs den
notification-level = Aviseringsnivå
period-start = Periodens början
period-end = Periodens slut
status-spend-limit-alert = Varning om kostnadsgräns
status-spend-limit-reached = Kostnadsgränsen har nåtts

## Subscription cancellation
subscription-cancelled-subject = Din uppsägning hos { $company } har bekräftats
subscription-cancelled-heading = Uppsägningen har bekräftats
subscription-cancelled-intro = Ditt abonnemang { $plan } är aktivt till och med den sista dagen som anges nedan.
cancellation-received = Uppsägningen mottogs
cancellation-received-at = { $date } kl. { $time } UTC
last-day-of-service = Sista dag med tillgång till tjänsten

## Feature request answered
feature-request-subject = Nytt om ditt önskemål hos { $company }
feature-request-accepted-heading = Ditt önskemål har godkänts
feature-request-declined-heading = Nytt om ditt önskemål
feature-request-features = Önskemål
feature-request-status = Status
feature-request-status-accepted = Godkänt
feature-request-status-declined = Avslaget

## Expiring card
payment-method-expiring-subject = Din betalningsmetod för { $company } går snart ut
payment-method-expiring-heading = Ditt kort går snart ut
payment-method-expiring-intro = Din betalningsmetod ({ $method }) går ut den { $date }. Uppdatera den så att ditt abonnemang kan förnyas utan avbrott.
payment-method-label = Betalningsmetod
payment-method-expires = Går ut
update-card = Uppdatera betalningsmetod

## Renewal reminder
renewal-reminder-renewing-subject = Ditt abonnemang hos { $company } förnyas snart
renewal-reminder-renewing-heading = Ditt abonnemang förnyas snart
renewal-reminder-renewing-intro = Ditt abonnemang { $plan } förnyas automatiskt den { $date }.
renewal-reminder-ending-subject = Ditt abonnemang hos { $company } löper snart ut
renewal-reminder-ending-heading = Ditt abonnemang löper snart ut
renewal-reminder-ending-intro = Ditt abonnemang { $plan } löper ut den { $date }. Kontakta oss om du vill fortsätta.
renewal-reminder-renews-on = Förnyas den
renewal-reminder-ends-on = Upphör den
renewal-reminder-next-term-ends = Nästa period upphör
renewal-reminder-price-change = Prisändring
renewal-reminder-uplift = +{ $percent } %
renewal-reminder-opt-out-by = Avstå från förnyelse senast

## Trials
trial-ending-subject = Din provperiod hos { $company } slutar den { $date }
trial-ending-heading = Din provperiod slutar snart
trial-ending-charged-intro = Din provperiod för { $plan } slutar den { $date }. Därefter dras { $amount } från din sparade betalningsmetod.
trial-ending-charged-intro-no-amount = Din provperiod för { $plan } slutar den { $date }. Därefter börjar vi debitera via din sparade betalningsmetod.
trial-ending-invoiced-intro = Din provperiod för { $plan } slutar den { $date }. Därefter utfärdas din första faktura på { $amount } med dina vanliga betalningsvillkor.
trial-ending-invoiced-intro-no-amount = Din provperiod för { $plan } slutar den { $date }. Därefter börjar vi fakturera dig med dina vanliga betalningsvillkor.
trial-ending-ends-intro = Din provperiod för { $plan } slutar den { $date }. Då upphör även ditt abonnemang. Inget belopp dras.
trial-ending-switches-intro = Din provperiod för { $plan } slutar den { $date }. Ditt abonnemang övergår då till { $next }.
trial-ending-no-method-heading = Lägg till en betalningsmetod för att behålla ditt abonnemang
trial-ending-no-method-intro = Din provperiod för { $plan } slutar den { $date } och du har ingen sparad betalningsmetod.
trial-ending-no-method-await = Utan en betalningsmetod pausas ditt abonnemang tills den första fakturan har betalats.
trial-ending-no-method-cancel = Utan en betalningsmetod upphör ditt abonnemang den { $date }.
trial-ending-no-method-switch = Utan en betalningsmetod övergår ditt abonnemang till { $next } den { $date }.
trial-ending-no-method-ask = Lägg till en betalningsmetod före { $date } för att fortsätta med { $plan }.
trial-manage-before = Du kan ändra eller säga upp ditt abonnemang i faktureringsportalen före { $date }.
trial-first-payment = Första betalningen
trial-first-invoice = Första fakturan
trial-charged-on = Dras den { $date }
trial-invoiced-on = Faktureras den { $date }
trial-plan = Abonnemang
trial-starts-on = Provperioden började
trial-ends-on = Provperioden slutar
trial-ended-on = Provperioden slutade
trial-next-plan = Nästa abonnemang
trial-started-subject = Din provperiod hos { $company } har börjat
trial-started-heading = Din provperiod har börjat
trial-started-intro = Din provperiod för { $plan } slutar den { $date }. Därefter dras { $amount } { $interval } från din sparade betalningsmetod tills du säger upp abonnemanget.
trial-started-intro-no-amount = Din provperiod för { $plan } slutar den { $date }. Därefter debiterar vi via din sparade betalningsmetod tills du säger upp abonnemanget.
trial-after-trial = Efter provperioden
trial-charged-from = { $interval } från den { $date }
trial-per-month = per månad
trial-per-quarter = var tredje månad
trial-per-half-year = var sjätte månad
trial-per-year = per år
trial-ended-subject = Din provperiod hos { $company } har tagit slut
trial-ended-heading = Din provperiod har tagit slut
trial-ended-cancelled-intro = Din provperiod för { $plan } slutade den { $date }. Ditt abonnemang upphörde då och inget belopp drogs.
trial-ended-switched-intro = Din provperiod slutade den { $date }. Ditt abonnemang har nu övergått till { $plan }.
trial-ended-awaiting-payment-intro = Din provperiod för { $plan } slutade den { $date }. Lägg till en betalningsmetod och betala din första faktura för att fortsätta med abonnemanget.
manage-subscription = Hantera abonnemang
view-plans = Visa abonnemang

## Price change notice
price-change-notice-subject = Dina priser hos { $company } ändras den { $date }
price-change-notice-heading = Dina priser ändras
price-change-notice-intro = Från och med den { $date } faktureras ditt abonnemang { $plan } enligt de nya priserna.
price-change-notice-caption = Baserat på din senaste användning, per månad exklusive moms
price-change-notice-caption-recurring = Återkommande avgifter per månad efter rabatter, exklusive moms. Användning faktureras efter förbrukning.
price-change-notice-caption-quarter = Återkommande avgifter per kvartal efter rabatter, exklusive moms. Användning faktureras efter förbrukning.
price-change-notice-caption-half-year = Återkommande avgifter per halvår efter rabatter, exklusive moms. Användning faktureras efter förbrukning.
price-change-notice-caption-year = Återkommande avgifter per år efter rabatter, exklusive moms. Användning faktureras efter förbrukning.
price-change-notice-per-unit = { $name } (per enhet)
price-change-notice-today = I dag
price-change-notice-from = Från den { $date }
price-change-notice-questions = Har du frågor? Svara på det här mejlet så hjälper vi dig.
price-change-notice-billing = Fakturering
price-change-notice-billing-change = { $to } i stället för { $from }
price-change-notice-period-month = varje månad
price-change-notice-period-quarter = varje kvartal
price-change-notice-period-half-year = var sjätte månad
price-change-notice-period-year = varje år

## Rollout review
rollout-review-subject = { $count ->
    [one] Ett konto att granska i { $rollout }
   *[other] { $count } konton att granska i { $rollout }
}
rollout-review-rollout = Införande
rollout-review-accounts = Konton att granska
rollout-review-intro = En prisändring är planerad. Godkänn, justera eller behåll villkoren för varje konto. Villkoren ändras först när du har fattat ett beslut.
rollout-review-cta = Granska mina konton
rollout-review-due = Besluta senast
rollout-review-intro-keep = En prisändring är planerad. Godkänn, justera eller behåll villkoren för varje konto senast den { $date }. Konton utan beslut behåller sina nuvarande villkor.
rollout-review-intro-accept = En prisändring är planerad. Godkänn, justera eller behåll villkoren för varje konto senast den { $date }. För konton utan beslut genomförs den föreslagna ändringen.
rollout-review-reminder-subject = { $count ->
    [one] Ett konto återstår att granska i { $rollout } senast den { $date }
   *[other] { $count } konton återstår att granska i { $rollout } senast den { $date }
}
price-change-withdrawn-subject = Din prisändring hos { $company } den { $date } har ställts in
price-change-withdrawn-heading = Dina priser förblir oförändrade
price-change-withdrawn-intro = Den aviserade prisändringen den { $date } för ditt abonnemang { $plan } ställs in. Du behåller dina nuvarande priser.
price-change-withdrawn-caption = Ditt abonnemang
price-change-withdrawn-plan = Abonnemang
price-change-withdrawn-prices = Priser
price-change-withdrawn-unchanged = Oförändrade
