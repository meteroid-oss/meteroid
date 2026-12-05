# Kunden-E-Mails — feste Texte und die vorbelegten Standard-Erinnerungen.
# $company = Markenname der Einheit, $number = Belegnummer, $amount = formatierter Betrag, $legal_name = Firmenname der Einheit.

## Invoice ready (kind invoice_ready)
invoice-ready-subject = Ihre Rechnung von { $company } ist verfügbar
invoice-ready-heading = Ihre Rechnung ist verfügbar

## Receipt (kind invoice_paid)
invoice-paid-subject = Ihre Zahlungsbestätigung von { $company }
invoice-paid-heading = Vielen Dank für Ihre Zahlung!

## Quote (kind quote_ready)
quote-ready-subject = Angebot { $number } von { $company }
quote-ready-heading = Sie haben ein Angebot erhalten

## Quote signature code (one-time code before signing)
quote-signature-code-subject = Ihr Code zum Unterzeichnen des Angebots { $number }
quote-signature-code-heading = Ihr Signaturcode
quote-signature-code-intro = Geben Sie diesen Code ein, um das Angebot { $number } von { $company } zu unterzeichnen. Er läuft in { $minutes } Minuten ab.
quote-signature-code-ignore = Wenn Sie nicht versucht haben, dieses Angebot zu unterzeichnen, ignorieren Sie diese E-Mail.

## Quote discussion (a message or a change request)
quote-message-subject = Neue Nachricht zum Angebot { $number }
quote-changes-requested-subject = Änderungen am Angebot { $number } angefragt
quote-message-heading = { $author } hat eine Nachricht zum Angebot { $number } gesendet
quote-changes-requested-heading = { $author } bittet um Änderungen am Angebot { $number }
view-quote = Angebot ansehen
quote-customer = Kunde

## Quote accepted (kind quote_accepted), and its outcome to the team
quote-accepted-subject = Angebot { $number } von { $company } ist angenommen
quote-accepted-heading = Ihr Angebot ist angenommen
quote-seller = Von
quote-accepted-on = Angenommen am
view-signed-quote = Unterzeichnetes Angebot ansehen
quote-outcome-accepted-subject = { $customer } hat das Angebot { $number } angenommen
quote-outcome-declined-subject = { $customer } hat das Angebot { $number } abgelehnt

## Credit note (kind credit_note_issued)
credit-note-issued-subject = Ihre Rechnungskorrektur { $number } von { $company }
credit-note-issued-heading = Eine Rechnungskorrektur wurde ausgestellt

## Payment failed (kind payment_failed)
payment-failed-subject = Die Zahlung für Rechnung { $number } konnte nicht verarbeitet werden
payment-failed-heading = Ihre Zahlung konnte nicht verarbeitet werden
payment-failed-intro = Bitte überprüfen Sie Ihre Zahlungsmethode und wiederholen Sie die Zahlung über den untenstehenden Link.

## Authentication required (kind authentication_required, 3-D Secure)
authentication-required-subject = Bitte bestätigen Sie Ihre Zahlung für Rechnung { $number }
authentication-required-heading = Ihre Bank bittet Sie, diese Zahlung zu bestätigen
authentication-required-intro = Ihre Bank verlangt eine Bestätigung, bevor { $amount } abgebucht werden. Das dauert nur wenige Sekunden.

## Zahlungsmethode (Art payment_method_requested: Abrechnung von einem anderen Anbieter umgezogen)
payment-method-requested-subject = Handlungsbedarf: Fügen Sie eine Zahlungsmethode für Ihr { $company }-Abonnement hinzu
payment-method-requested-heading = Fügen Sie eine Zahlungsmethode hinzu, um Ihr Abonnement zu behalten
payment-method-requested-intro = { $company } rechnet Ihr Abonnement jetzt direkt ab statt über { $provider }. Ihr Tarif und Ihr Preis bleiben gleich.
payment-method-requested-by = Bitte fügen Sie vor dem { $date } eine Zahlungsmethode hinzu, damit Ihre nächste Zahlung erfolgen kann.
payment-method-requested-anytime = Bitte fügen Sie eine Zahlungsmethode hinzu, damit Ihre nächste Zahlung erfolgen kann.
payment-method-requested-hedge = Wenn Sie bereits eine hinzugefügt haben, können Sie diese E-Mail ignorieren.
payment-method-requested-heading-by = Fügen Sie vor dem { $date } eine Zahlungsmethode hinzu
payment-method-moving-intro = { $company } verlegt die Abrechnung Ihres Abonnements am { $date } von { $provider } direkt zu { $company }. Ihr Tarif und Ihr Preis bleiben gleich.
payment-method-moving-kept-cards = { $provider } kann gespeicherte Karten nicht übertragen, daher bitten wir Sie, eine hinzuzufügen. Ihre Rechnungen kommen dann von { $company }, das auch die Steuer berechnet.
payment-method-moving-no-reuse = Wir können die bei { $provider } gespeicherte Karte nicht weiterverwenden, daher bitten wir Sie, eine zu bestätigen.
payment-method-moving-paypal = { $provider } kann PayPal-Zahlungen nicht übertragen, daher bitten wir Sie, eine Zahlungsmethode hinzuzufügen.
payment-method-moving-invoice = Sie zahlen derzeit per Rechnung. Fügen Sie eine Zahlungsmethode hinzu, damit Ihre Zahlungen automatisch eingezogen werden.
payment-method-link-hedge = Mit diesem Link melden Sie sich in Ihrem Abrechnungsportal von { $company } an. Ist er abgelaufen, können Sie auf der Seite einen neuen anfordern. Wenn Sie bereits eine Zahlungsmethode hinzugefügt haben, können Sie diese E-Mail ignorieren.
payment-method-stop = Diese Erinnerungen abbestellen
add-payment-method = Zahlungsmethode hinzufügen

## Summary box labels (no trailing colon: shown as a label/value table)
invoice-number = Rechnungsnummer
invoice-date = Rechnungsdatum
amount-due = Fälliger Betrag
amount-paid = Gezahlter Betrag
amount-carried = Übertragen
credit-note-number = Nummer der Rechnungskorrektur
amount-credited = Gutgeschriebener Betrag
quote-number = Angebotsnummer
valid-until = Gültig bis
# $date = a long localized date, under the headline amount.
due-on = Fällig am { $date }
collected-with-next-invoice = Wird mit Ihrer nächsten Rechnung eingezogen

## Status badges, next to the headline amount
status-paid = Bezahlt
status-payment-failed = Zahlung fehlgeschlagen
status-action-required = Aktion erforderlich

## Summary headline ($plan = plan name; the plain line when the invoice has none)
invoice-ready-plan-period = Diese Rechnung umfasst Ihr Abonnement { $plan } vom { $start } bis { $end }.
invoice-ready-plan = Diese Rechnung betrifft Ihr Abonnement { $plan }.
invoice-paid-plan-period = Diese Zahlung umfasst Ihr Abonnement { $plan } vom { $start } bis { $end }.
invoice-paid-plan = Diese Zahlung betrifft Ihr Abonnement { $plan }.

## Buttons
view-and-pay = Ansehen und bezahlen
view-invoice = Rechnung ansehen
pay-invoice = Rechnung bezahlen
confirm-payment = Zahlung bestätigen
update-payment-method = Zahlungsmethode aktualisieren und bezahlen
view-credit-note = Rechnungskorrektur ansehen
view-and-sign-quote = Angebot ansehen und unterzeichnen

## Layout
already-paid-disregard = Falls Sie bereits bezahlt haben, betrachten Sie diese E-Mail bitte als gegenstandslos.
powered-by = Bereitgestellt von Meteroid
test-mode-notice = Testmodus: aus einer Nicht-Produktionsumgebung gesendet.

## Seeded default reminder sequence: steps -3 / 0 / +7 / +14, copied into payment_reminder_step.content.
reminder-default-before-subject = Rechnung { "{{invoice_number}}" } ist am { "{{due_date}}" } fällig
reminder-default-before-body =
    Guten Tag { "{{customer_name}}" },

    zur Erinnerung: Rechnung { "{{invoice_number}}" } über { "{{amount_due}}" } ist am { "{{due_date}}" } fällig.

reminder-default-due-subject = Rechnung { "{{invoice_number}}" } ist heute fällig
reminder-default-due-body =
    Guten Tag { "{{customer_name}}" },

    Rechnung { "{{invoice_number}}" } über { "{{amount_due}}" } ist heute fällig. Falls Sie bereits bezahlt haben, danken wir Ihnen und bitten Sie, diese E-Mail zu ignorieren.

reminder-default-overdue-subject = Rechnung { "{{invoice_number}}" } ist seit { "{{days_overdue}}" } Tagen überfällig
reminder-default-overdue-body =
    Guten Tag { "{{customer_name}}" },

    für Rechnung { "{{invoice_number}}" } ({ "{{amount_due}}" }), fällig am { "{{due_date}}" }, ist bei uns noch keine Zahlung eingegangen.

reminder-default-final-subject = Letzte Mahnung: Rechnung { "{{invoice_number}}" }
reminder-default-final-body =
    Guten Tag { "{{customer_name}}" },

    Rechnung { "{{invoice_number}}" } ist inzwischen seit { "{{days_overdue}}" } Tagen überfällig. Bitte begleichen Sie { "{{amount_due}}" } innerhalb von 7 Tagen, um eine Unterbrechung des Dienstes zu vermeiden.

## Prepaid-Guthaben (Arten wallet_balance_low, auto_top_up_failed). $threshold und $amount sind formatierte Beträge.
wallet-balance-low-subject = Ihr Prepaid-Guthaben bei { $company } ist niedrig
wallet-balance-low-heading = Ihr Prepaid-Guthaben ist niedrig
wallet-balance-low-intro = Ihr verfügbares Guthaben liegt unter { $threshold }. Laden Sie Guthaben auf, damit Ihre Nutzung weiterhin gedeckt ist.
auto-top-up-failed-subject = Ihre automatische Aufladung bei { $company } konnte nicht abgebucht werden
auto-top-up-failed-heading = Ihre automatische Aufladung konnte nicht abgebucht werden
auto-top-up-failed-intro = Wir konnten { $amount } für die Aufladung Ihres Guthabens nicht abbuchen. Bitte laden Sie Ihr Guthaben manuell auf und überprüfen Sie Ihre Zahlungsmethode.
auto-top-up-suspended-subject = Automatische Aufladungen Ihres Guthabens bei { $company } sind pausiert
auto-top-up-suspended-heading = Automatische Aufladungen sind pausiert
auto-top-up-suspended-intro = Ihre automatische Aufladung von { $amount } ist nach einem Zahlungsproblem pausiert. Überprüfen Sie Ihre Zahlungsmethode und Ihre Aufladeeinstellungen, um sie fortzusetzen.
wallet-balance-low-intro-contact = Ihr verfügbares Guthaben liegt unter { $threshold }. Wenden Sie sich an { $company }, um Guthaben aufzuladen.
auto-top-up-failed-intro-contact = Wir konnten { $amount } für die Aufladung Ihres Guthabens nicht abbuchen. Bitte überprüfen Sie Ihre Zahlungsmethode oder wenden Sie sich an { $company }, um Guthaben aufzuladen.
auto-top-up-suspended-intro-contact = Ihre automatische Aufladung von { $amount } ist nach einem Zahlungsproblem pausiert. Wenden Sie sich an { $company }, um sie fortzusetzen.
auto-top-up-reversed-intro = Automatische Aufladungen sind pausiert, weil { $amount } einer Aufladezahlung erstattet oder angefochten wurden. Überprüfen Sie Ihre Zahlungsmethode und Ihre Aufladeeinstellungen, um sie fortzusetzen.
auto-top-up-reversed-intro-contact = Automatische Aufladungen sind pausiert, weil { $amount } einer Aufladezahlung erstattet oder angefochten wurden. Wenden Sie sich an { $company }, um sie fortzusetzen.
available-balance = Verfügbares Guthaben
alert-threshold = Warnschwelle
top-up-amount = Aufladebetrag
reversed-payment-amount = Erstattet oder angefochten
status-low-balance = Niedriges Guthaben
status-paused = Pausiert

## Ausgabenlimit (Arten spend_limit_threshold, spend_limit_reached). $level ist ein Prozentwert, $limit ein formatierter Betrag, $date ein langes Datum.
spend-limit-threshold-subject = Ihre Nutzungskosten bei { $company } haben { $level } Ihres Ausgabenlimits erreicht
spend-limit-threshold-heading = Ihre Nutzungskosten haben { $level } Ihres Ausgabenlimits erreicht
spend-limit-threshold-intro = Ihre Nutzungskosten in diesem Abrechnungszeitraum haben { $level } Ihres Ausgabenlimits von { $limit } erreicht, einschließlich noch nicht abgerechneter Nutzung.
spend-limit-reached-subject = Ihre Nutzungskosten bei { $company } haben Ihr Ausgabenlimit erreicht
spend-limit-reached-heading = Ihre Nutzungskosten haben Ihr Ausgabenlimit erreicht
spend-limit-reached-intro = Ihre Nutzungskosten in diesem Abrechnungszeitraum haben Ihr Ausgabenlimit von { $limit } erreicht, einschließlich noch nicht abgerechneter Nutzung.
spend-limit-notify-only = Dieses Limit sendet nur Benachrichtigungen: Ihre Nutzung läuft darüber hinaus weiter.
spend-limit-stops-ahead = Bei diesem Limit wird Ihre Nutzung bis zum { $date } angehalten oder bis das Limit erhöht wird.
spend-limit-stops-now = Ihre Nutzung ist bis zum { $date } angehalten oder bis das Limit erhöht wird.
spend-limit-stops-ahead-open = Bei diesem Limit wird Ihre Nutzung angehalten, bis das Limit erhöht wird.
spend-limit-stops-now-open = Ihre Nutzung ist angehalten, bis das Limit erhöht wird.
spend-limit-spend = Nutzungskosten in diesem Zeitraum
spend-limit-amount = Ausgabenlimit
spend-limit-resets = Zurückgesetzt am
notification-level = Benachrichtigungsstufe
period-start = Beginn des Zeitraums
period-end = Ende des Zeitraums
status-spend-limit-alert = Ausgabenlimit-Warnung
status-spend-limit-reached = Ausgabenlimit erreicht

## Kündigung (Art subscription_cancelled). $plan ist der Name des Tarifs.
subscription-cancelled-subject = Bestätigung Ihrer Kündigung bei { $company }
subscription-cancelled-heading = Kündigung bestätigt
subscription-cancelled-intro = Ihr Abonnement { $plan } bleibt bis zum unten genannten letzten Leistungstag aktiv.
cancellation-received = Kündigung eingegangen am
# $date = ein langes lokalisiertes Datum, $time = HH:MM in UTC.
cancellation-received-at = { $date } um { $time } Uhr (UTC)
last-day-of-service = Letzter Leistungstag

feature-request-subject = Neuigkeiten zu Ihrer Anfrage bei { $company }
feature-request-accepted-heading = Ihre Anfrage wurde angenommen
feature-request-declined-heading = Neuigkeiten zu Ihrer Anfrage
feature-request-features = Angefragt
feature-request-status = Status
feature-request-status-accepted = Angenommen
feature-request-status-declined = Abgelehnt

## Ablaufende Karte (Typ payment_method_expiring). $method z. B. "Visa •••• 4242", $date ein langes lokalisiertes Datum.
payment-method-expiring-subject = Ihre Zahlungsmethode für { $company } läuft bald ab
payment-method-expiring-heading = Ihre Karte läuft bald ab
payment-method-expiring-intro = Ihre { $method } läuft am { $date } ab. Aktualisieren Sie sie, damit Ihr Abonnement ohne Unterbrechung verlängert wird.
payment-method-label = Zahlungsmethode
payment-method-expires = Gültig bis
update-card = Zahlungsmethode aktualisieren

## Renewal reminder (kind renewal_reminder). $plan is the plan name, $date a long localized date.
renewal-reminder-renewing-subject = Ihr { $company }-Abonnement verlängert sich bald
renewal-reminder-renewing-heading = Ihr Abonnement verlängert sich bald
renewal-reminder-renewing-intro = Ihr Abonnement { $plan } verlängert sich am { $date } automatisch.
renewal-reminder-ending-subject = Ihr { $company }-Abonnement endet bald
renewal-reminder-ending-heading = Ihr Abonnement endet bald
renewal-reminder-ending-intro = Ihr Abonnement { $plan } endet am { $date }. Kontaktieren Sie uns, um es fortzuführen.
renewal-reminder-renews-on = Verlängerung am
renewal-reminder-ends-on = Endet am
renewal-reminder-next-term-ends = Nächste Laufzeit endet
renewal-reminder-price-change = Preisänderung
# $percent = the uplift, as a decimal.
renewal-reminder-uplift = +{ $percent } %
renewal-reminder-opt-out-by = Kündigung möglich bis

## Testphasen (Arten trial_ending, trial_started, trial_ended). $plan und $next sind Tarifnamen, $date ein langes Datum
## (das Ende einer Testphase: der Tag, an dem die Abrechnung beginnt), $amount ein formatierter Betrag, $interval z. B. „pro Monat“.
trial-ending-subject = Ihre Testphase bei { $company } endet am { $date }
trial-ending-heading = Ihre Testphase endet bald
trial-ending-charged-intro = Ihre Testphase für { $plan } endet am { $date }. Danach wird Ihre hinterlegte Zahlungsmethode mit { $amount } belastet.
trial-ending-charged-intro-no-amount = Ihre Testphase für { $plan } endet am { $date }. Danach beginnt die Abrechnung über Ihre hinterlegte Zahlungsmethode.
trial-ending-invoiced-intro = Ihre Testphase für { $plan } endet am { $date }. Danach wird Ihre erste Rechnung über { $amount } zu Ihren üblichen Zahlungsbedingungen ausgestellt.
trial-ending-invoiced-intro-no-amount = Ihre Testphase für { $plan } endet am { $date }. Danach beginnt die Abrechnung per Rechnung zu Ihren üblichen Zahlungsbedingungen.
trial-ending-ends-intro = Ihre Testphase für { $plan } endet am { $date }, und Ihr Abonnement endet mit ihr. Es wird nichts berechnet.
trial-ending-switches-intro = Ihre Testphase für { $plan } endet am { $date }. Ihr Abonnement wechselt danach in den Tarif { $next }.
trial-ending-no-method-heading = Fügen Sie eine Zahlungsmethode hinzu, um Ihr Abonnement zu behalten
trial-ending-no-method-intro = Ihre Testphase für { $plan } endet am { $date }, und es ist keine Zahlungsmethode hinterlegt.
trial-ending-no-method-await = Ohne Zahlungsmethode wird Ihr Abonnement pausiert, bis die erste Rechnung bezahlt ist.
trial-ending-no-method-cancel = Ohne Zahlungsmethode endet Ihr Abonnement am { $date }.
trial-ending-no-method-switch = Ohne Zahlungsmethode wechselt Ihr Abonnement am { $date } in den Tarif { $next }.
trial-ending-no-method-ask = Fügen Sie vor dem { $date } eine hinzu, um mit { $plan } fortzufahren.
trial-manage-before = Sie können Ihr Abonnement bis zum { $date } in Ihrem Abrechnungsportal ändern oder kündigen.
trial-first-payment = Erste Zahlung
trial-first-invoice = Erste Rechnung
trial-charged-on = Belastung am { $date }
trial-invoiced-on = Rechnung am { $date }
trial-plan = Tarif
trial-starts-on = Beginn der Testphase
trial-ends-on = Ende der Testphase
trial-ended-on = Testphase beendet am
trial-next-plan = Nächster Tarif
trial-started-subject = Ihre Testphase bei { $company } hat begonnen
trial-started-heading = Ihre Testphase hat begonnen
trial-started-intro = Ihre Testphase für { $plan } endet am { $date }. Danach wird Ihre hinterlegte Zahlungsmethode bis zur Kündigung mit { $amount } { $interval } belastet.
trial-started-intro-no-amount = Ihre Testphase für { $plan } endet am { $date }. Danach beginnt die Abrechnung über Ihre hinterlegte Zahlungsmethode bis zur Kündigung.
trial-after-trial = Nach der Testphase
trial-charged-from = { $interval } ab dem { $date }
trial-per-month = pro Monat
trial-per-quarter = alle 3 Monate
trial-per-half-year = alle 6 Monate
trial-per-year = pro Jahr
trial-ended-subject = Ihre Testphase bei { $company } ist beendet
trial-ended-heading = Ihre Testphase ist beendet
trial-ended-cancelled-intro = Ihre Testphase für { $plan } endete am { $date }, und Ihr Abonnement endete mit ihr. Es wurde nichts berechnet.
trial-ended-switched-intro = Ihre Testphase endete am { $date }. Ihr Abonnement läuft jetzt im Tarif { $plan }.
trial-ended-awaiting-payment-intro = Ihre Testphase für { $plan } endete am { $date }. Fügen Sie eine Zahlungsmethode hinzu und begleichen Sie Ihre erste Rechnung, um Ihr Abonnement fortzusetzen.
manage-subscription = Abonnement verwalten
view-plans = Tarife ansehen
## Price change notice (kind price_change_notice). $plan is the plan name, $date a long localized date.
price-change-notice-subject = Ihre Preise bei { $company } ändern sich am { $date }
price-change-notice-heading = Ihre Preise ändern sich
price-change-notice-intro = Ab dem { $date } wird Ihr Abonnement { $plan } zu neuen Preisen abgerechnet.
price-change-notice-caption = Auf Basis Ihrer aktuellen Nutzung, pro Monat netto
price-change-notice-caption-recurring = Wiederkehrende Gebühren pro Monat, nach Rabatten, netto. Nutzung wird nach Verbrauch abgerechnet.
price-change-notice-caption-quarter = Wiederkehrende Gebühren pro Quartal, nach Rabatten, netto. Nutzung wird nach Verbrauch abgerechnet.
price-change-notice-caption-half-year = Wiederkehrende Gebühren pro Halbjahr, nach Rabatten, netto. Nutzung wird nach Verbrauch abgerechnet.
price-change-notice-caption-year = Wiederkehrende Gebühren pro Jahr, nach Rabatten, netto. Nutzung wird nach Verbrauch abgerechnet.
price-change-notice-per-unit = { $name } (pro Einheit)
price-change-notice-today = Heute
price-change-notice-from = Ab dem { $date }
price-change-notice-questions = Fragen? Antworten Sie einfach auf diese E-Mail, wir helfen Ihnen gerne weiter.
price-change-notice-billing = Abrechnung
price-change-notice-billing-change = { $to } statt { $from }
price-change-notice-period-month = monatlich
price-change-notice-period-quarter = vierteljährlich
price-change-notice-period-half-year = halbjährlich
price-change-notice-period-year = jährlich
## Rollout review (to an account owner). $rollout is the rollout's name, $count the accounts to review.
rollout-review-subject = { $count ->
    [one] Eines Ihrer Konten ist in { $rollout } zu prüfen
   *[other] { $count } Ihrer Konten sind in { $rollout } zu prüfen
}
rollout-review-rollout = Rollout
rollout-review-accounts = Zu prüfende Konten
rollout-review-intro = Eine Preisänderung wurde geplant. Übernehmen, anpassen oder beibehalten Sie jedes Ihrer Konten: keines ändert sich vor Ihrer Entscheidung.
rollout-review-cta = Meine Konten prüfen
rollout-review-due = Entscheiden bis
rollout-review-intro-keep = Eine Preisänderung ist geplant. Akzeptieren, anpassen oder belassen Sie jedes Ihrer Konten bis zum { $date }: Konten ohne Entscheidung bleiben dann unverändert.
rollout-review-intro-accept = Eine Preisänderung ist geplant. Akzeptieren, anpassen oder belassen Sie jedes Ihrer Konten bis zum { $date }: Konten ohne Entscheidung werden dann wie vorgeschlagen umgestellt.
rollout-review-reminder-subject = { $count ->
    [one] Ein Konto in { $rollout } ist noch bis zum { $date } zu prüfen
   *[other] { $count } Konten in { $rollout } sind noch bis zum { $date } zu prüfen
}
price-change-withdrawn-subject = Die Preisänderung bei { $company } zum { $date } entfällt
price-change-withdrawn-heading = Ihre Preise bleiben gleich
price-change-withdrawn-intro = Die für den { $date } angekündigte Preisänderung Ihres Abonnements { $plan } findet nicht statt. Ihre aktuellen Preise bleiben bestehen.
price-change-withdrawn-caption = Ihr Abonnement
price-change-withdrawn-plan = Tarif
price-change-withdrawn-prices = Preise
price-change-withdrawn-unchanged = Unverändert
