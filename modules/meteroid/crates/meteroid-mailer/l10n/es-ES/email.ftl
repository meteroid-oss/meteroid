# Correos a clientes — textos fijos y el contenido predeterminado de los recordatorios.
# $company = nombre comercial de la entidad, $number = número del documento, $amount = importe formateado, $legal_name = razón social de la entidad.

## Invoice ready (kind invoice_ready)
invoice-ready-subject = Su factura de { $company } está disponible
invoice-ready-heading = Su factura está disponible

## Receipt (kind invoice_paid)
invoice-paid-subject = Su recibo de { $company }
invoice-paid-heading = ¡Gracias por su pago!

## Quote (kind quote_ready)
quote-ready-subject = Presupuesto { $number } de { $company }
quote-ready-heading = Ha recibido un presupuesto

## Quote signature code (one-time code before signing)
quote-signature-code-subject = Su código para firmar el presupuesto { $number }
quote-signature-code-heading = Su código de firma
quote-signature-code-intro = Introduzca este código para firmar el presupuesto { $number } de { $company }. Caduca en { $minutes } minutos.
quote-signature-code-ignore = Si no ha intentado firmar este presupuesto, ignore este correo.

## Quote discussion (a message or a change request)
quote-message-subject = Nuevo mensaje sobre el presupuesto { $number }
quote-changes-requested-subject = Cambios solicitados en el presupuesto { $number }
quote-message-heading = { $author } ha enviado un mensaje sobre el presupuesto { $number }
quote-changes-requested-heading = { $author } solicita cambios en el presupuesto { $number }
view-quote = Ver presupuesto
quote-customer = Cliente

## Quote accepted (kind quote_accepted), and its outcome to the team
quote-accepted-subject = El presupuesto { $number } de { $company } está aceptado
quote-accepted-heading = Su presupuesto está aceptado
quote-seller = De
quote-accepted-on = Aceptado el
view-signed-quote = Ver presupuesto firmado
quote-outcome-accepted-subject = { $customer } aceptó el presupuesto { $number }
quote-outcome-declined-subject = { $customer } rechazó el presupuesto { $number }

## Credit note (kind credit_note_issued)
credit-note-issued-subject = Su factura rectificativa { $number } de { $company }
credit-note-issued-heading = Se ha emitido una factura rectificativa

## Payment failed (kind payment_failed)
payment-failed-subject = No se ha podido procesar el pago de la factura { $number }
payment-failed-heading = No se ha podido procesar su pago
payment-failed-intro = Compruebe su método de pago y vuelva a intentar el pago mediante el enlace siguiente.

## Authentication required (kind authentication_required, 3-D Secure)
authentication-required-subject = Confirme su pago de la factura { $number }
authentication-required-heading = Su banco necesita que confirme este pago
authentication-required-intro = Su banco solicita una confirmación antes de cobrar { $amount }. Solo le llevará unos segundos.

## Método de pago (tipo payment_method_requested: la facturación cambió de proveedor)
payment-method-requested-subject = Acción necesaria: añada un método de pago para su suscripción a { $company }
payment-method-requested-heading = Añada un método de pago para conservar su suscripción
payment-method-requested-intro = { $company } factura ahora su suscripción directamente en lugar de { $provider }. Su plan y su precio no cambian.
payment-method-requested-by = Añada un método de pago antes del { $date } para que su próximo pago se realice correctamente.
payment-method-requested-anytime = Añada un método de pago para que su próximo pago se realice correctamente.
payment-method-requested-hedge = Si ya ha añadido uno, puede ignorar este correo.
payment-method-requested-heading-by = Añada un método de pago antes del { $date }
payment-method-moving-intro = { $company } traslada la facturación de su suscripción de { $provider } a { $company } directamente el { $date }. Su plan y su precio no cambian.
payment-method-moving-kept-cards = { $provider } no puede transferir las tarjetas guardadas, así que necesitamos que añada una. Sus facturas las emitirá { $company }, que también calcula el impuesto.
payment-method-moving-no-reuse = No podemos reutilizar la tarjeta guardada en { $provider }, así que necesitamos que confirme una.
payment-method-moving-paypal = { $provider } no puede transferir los pagos de PayPal, así que necesitamos que añada un método de pago.
payment-method-moving-invoice = Hoy paga por factura. Añada un método de pago para que sus pagos se cobren automáticamente.
payment-method-link-hedge = Este enlace le da acceso a su portal de facturación de { $company }. Si ha caducado, puede solicitar uno nuevo desde la página. Si ya ha añadido un método de pago, puede ignorar este correo.
payment-method-stop = Dejar de recibir estos recordatorios
add-payment-method = Añadir un método de pago

## Summary box labels (no trailing colon: shown as a label/value table)
invoice-number = Número de factura
invoice-date = Fecha de emisión
amount-due = Importe a pagar
amount-paid = Importe pagado
amount-carried = Trasladado
credit-note-number = Número de factura rectificativa
amount-credited = Importe abonado
quote-number = Número de presupuesto
valid-until = Válido hasta
# $date = a long localized date, under the headline amount.
due-on = Vence el { $date }
collected-with-next-invoice = Se cobrará con su próxima factura

## Status badges, next to the headline amount
status-paid = Pagado
status-payment-failed = Pago fallido
status-action-required = Acción requerida

## Summary headline ($plan = plan name; the plain line when the invoice has none)
invoice-ready-plan-period = Esta factura cubre su suscripción { $plan } del { $start } al { $end }.
invoice-ready-plan = Esta factura corresponde a su suscripción { $plan }.
invoice-paid-plan-period = Este pago cubre su suscripción { $plan } del { $start } al { $end }.
invoice-paid-plan = Este pago corresponde a su suscripción { $plan }.

## Buttons
view-and-pay = Ver y pagar
view-invoice = Ver factura
pay-invoice = Pagar la factura
confirm-payment = Confirmar el pago
update-payment-method = Actualizar el método de pago y pagar
view-credit-note = Ver la factura rectificativa
view-and-sign-quote = Ver y firmar el presupuesto

## Layout
already-paid-disregard = Si ya ha realizado el pago, ignore este correo electrónico.
powered-by = Con la tecnología de Meteroid
test-mode-notice = Modo de prueba: enviado desde un entorno que no es de producción.

## Seeded default reminder sequence: steps -3 / 0 / +7 / +14, copied into payment_reminder_step.content.
reminder-default-before-subject = La factura { "{{invoice_number}}" } vence el { "{{due_date}}" }
reminder-default-before-body =
    Hola { "{{customer_name}}" },

    Le recordamos que la factura { "{{invoice_number}}" } por { "{{amount_due}}" } vence el { "{{due_date}}" }.

reminder-default-due-subject = La factura { "{{invoice_number}}" } vence hoy
reminder-default-due-body =
    Hola { "{{customer_name}}" },

    La factura { "{{invoice_number}}" } por { "{{amount_due}}" } vence hoy. Si ya ha realizado el pago, le damos las gracias y le rogamos que ignore este correo electrónico.

reminder-default-overdue-subject = La factura { "{{invoice_number}}" } lleva { "{{days_overdue}}" } días vencida
reminder-default-overdue-body =
    Hola { "{{customer_name}}" },

    No hemos recibido el pago de la factura { "{{invoice_number}}" } ({ "{{amount_due}}" }), que venció el { "{{due_date}}" }.

reminder-default-final-subject = Último aviso: factura { "{{invoice_number}}" }
reminder-default-final-body =
    Hola { "{{customer_name}}" },

    La factura { "{{invoice_number}}" } lleva ya { "{{days_overdue}}" } días vencida. Le rogamos que abone { "{{amount_due}}" } en un plazo de 7 días para evitar cualquier interrupción del servicio.

## Saldo prepago (tipos wallet_balance_low, auto_top_up_failed). $threshold y $amount son importes formateados.
wallet-balance-low-subject = Su saldo prepago de { $company } es bajo
wallet-balance-low-heading = Su saldo prepago es bajo
wallet-balance-low-intro = Su saldo disponible es inferior a { $threshold }. Añada crédito para seguir cubriendo su consumo.
auto-top-up-failed-subject = No se ha podido cobrar su recarga automática de { $company }
auto-top-up-failed-heading = No se ha podido cobrar su recarga automática
auto-top-up-failed-intro = No hemos podido cobrar { $amount } para recargar su saldo. Recargue su saldo manualmente y compruebe su método de pago.
auto-top-up-suspended-subject = Las recargas automáticas de su saldo de { $company } están en pausa
auto-top-up-suspended-heading = Las recargas automáticas están en pausa
auto-top-up-suspended-intro = Su recarga automática de { $amount } está en pausa tras un problema con el pago. Revise su método de pago y la configuración de recarga para reactivarla.
wallet-balance-low-intro-contact = Su saldo disponible es inferior a { $threshold }. Póngase en contacto con { $company } para añadir crédito.
auto-top-up-failed-intro-contact = No hemos podido cobrar { $amount } para recargar su saldo. Compruebe su método de pago o póngase en contacto con { $company } para añadir crédito.
auto-top-up-suspended-intro-contact = Su recarga automática de { $amount } está en pausa tras un problema con el pago. Póngase en contacto con { $company } para reactivarla.
auto-top-up-reversed-intro = Las recargas automáticas están en pausa porque se reembolsaron o impugnaron { $amount } de un pago de recarga. Revise su método de pago y la configuración de recarga para reactivarlas.
auto-top-up-reversed-intro-contact = Las recargas automáticas están en pausa porque se reembolsaron o impugnaron { $amount } de un pago de recarga. Póngase en contacto con { $company } para reactivarlas.
available-balance = Saldo disponible
alert-threshold = Umbral de alerta
top-up-amount = Importe de la recarga
reversed-payment-amount = Reembolsado o impugnado
status-low-balance = Saldo bajo
status-paused = En pausa

## Límite de gasto (tipos spend_limit_threshold, spend_limit_reached). $level es un porcentaje, $limit un importe formateado, $date una fecha larga.
spend-limit-threshold-subject = Tus cargos por uso en { $company } han alcanzado el { $level } de tu límite de gasto
spend-limit-threshold-heading = Tus cargos por uso han alcanzado el { $level } de tu límite de gasto
spend-limit-threshold-intro = Tus cargos por uso de este periodo de facturación han alcanzado el { $level } de tu límite de gasto de { $limit }, incluido el uso aún no facturado.
spend-limit-reached-subject = Tus cargos por uso en { $company } han alcanzado tu límite de gasto
spend-limit-reached-heading = Tus cargos por uso han alcanzado tu límite de gasto
spend-limit-reached-intro = Tus cargos por uso de este periodo de facturación han alcanzado tu límite de gasto de { $limit }, incluido el uso aún no facturado.
spend-limit-notify-only = Este límite solo envía alertas: tu uso continúa más allá.
spend-limit-stops-ahead = Al alcanzar este límite, tu uso se detiene hasta el { $date } o hasta que se aumente el límite.
spend-limit-stops-now = Tu uso se detiene hasta el { $date } o hasta que se aumente el límite.
spend-limit-stops-ahead-open = Al alcanzar este límite, tu uso se detiene hasta que se aumente el límite.
spend-limit-stops-now-open = Tu uso se detiene hasta que se aumente el límite.
spend-limit-spend = Cargos por uso del periodo
spend-limit-amount = Límite de gasto
spend-limit-resets = Se reinicia el
notification-level = Nivel de aviso
period-start = Inicio del periodo
period-end = Fin del periodo
status-spend-limit-alert = Alerta de límite de gasto
status-spend-limit-reached = Límite de gasto alcanzado

## Cancelación (tipo subscription_cancelled). $plan es el nombre del plan.
subscription-cancelled-subject = La cancelación de su suscripción de { $company } está confirmada
subscription-cancelled-heading = Cancelación confirmada
subscription-cancelled-intro = Su suscripción { $plan } sigue activa hasta el último día de servicio indicado abajo.
cancellation-received = Cancelación recibida el
# $date = una fecha larga localizada, $time = HH:MM en UTC.
cancellation-received-at = { $date } a las { $time } UTC
last-day-of-service = Último día de servicio

feature-request-subject = Novedades sobre su solicitud a { $company }
feature-request-accepted-heading = Su solicitud ha sido aceptada
feature-request-declined-heading = Novedades sobre su solicitud
feature-request-features = Solicitado
feature-request-status = Estado
feature-request-status-accepted = Aceptada
feature-request-status-declined = Rechazada

## Tarjeta que caduca (tipo payment_method_expiring). $method p. ej. "Visa •••• 4242", $date una fecha larga localizada.
payment-method-expiring-subject = Tu método de pago para { $company } caduca pronto
payment-method-expiring-heading = Tu tarjeta caduca pronto
payment-method-expiring-intro = Tu { $method } caduca el { $date }. Actualízala para que tu suscripción se siga renovando sin interrupciones.
payment-method-label = Método de pago
payment-method-expires = Caduca
update-card = Actualizar el método de pago

## Renewal reminder (kind renewal_reminder). $plan is the plan name, $date a long localized date.
renewal-reminder-renewing-subject = Su suscripción de { $company } se renueva pronto
renewal-reminder-renewing-heading = Su suscripción se renueva pronto
renewal-reminder-renewing-intro = Su suscripción { $plan } se renueva automáticamente el { $date }.
renewal-reminder-ending-subject = Su suscripción de { $company } termina pronto
renewal-reminder-ending-heading = Su suscripción termina pronto
renewal-reminder-ending-intro = Su suscripción { $plan } termina el { $date }. Contáctenos para mantenerla.
renewal-reminder-renews-on = Se renueva el
renewal-reminder-ends-on = Termina el
renewal-reminder-next-term-ends = Fin del próximo periodo
renewal-reminder-price-change = Cambio de precio
# $percent = the uplift, as a decimal.
renewal-reminder-uplift = +{ $percent } %
renewal-reminder-opt-out-by = Cancelación posible hasta

## Pruebas (tipos trial_ending, trial_started, trial_ended). $plan y $next son nombres de planes, $date una fecha larga
## (el fin de una prueba: el día en que empieza la facturación), $amount un importe formateado, $interval p. ej. «al mes».
trial-ending-subject = Su prueba de { $company } termina el { $date }
trial-ending-heading = Su prueba termina pronto
trial-ending-charged-intro = Su prueba de { $plan } termina el { $date }. Entonces se cargarán { $amount } en su método de pago registrado.
trial-ending-charged-intro-no-amount = Su prueba de { $plan } termina el { $date }. Entonces empezará la facturación en su método de pago registrado.
trial-ending-invoiced-intro = Su prueba de { $plan } termina el { $date }. Entonces se emitirá su primera factura, de { $amount }, con sus condiciones de pago habituales.
trial-ending-invoiced-intro-no-amount = Su prueba de { $plan } termina el { $date }. Entonces empezará la facturación, con sus condiciones de pago habituales.
trial-ending-ends-intro = Su prueba de { $plan } termina el { $date } y su suscripción termina con ella. No se cobrará nada.
trial-ending-switches-intro = Su prueba de { $plan } termina el { $date }. Entonces su suscripción pasará al plan { $next }.
trial-ending-no-method-heading = Añada un método de pago para mantener su suscripción
trial-ending-no-method-intro = Su prueba de { $plan } termina el { $date } y no tiene ningún método de pago registrado.
trial-ending-no-method-await = Sin él, su suscripción quedará en pausa hasta que se pague su primera factura.
trial-ending-no-method-cancel = Sin él, su suscripción terminará el { $date }.
trial-ending-no-method-switch = Sin él, su suscripción pasará al plan { $next } el { $date }.
trial-ending-no-method-ask = Añada uno antes del { $date } para continuar con { $plan }.
trial-manage-before = Puede modificar o cancelar su suscripción desde su portal de facturación antes del { $date }.
trial-first-payment = Primer pago
trial-first-invoice = Primera factura
trial-charged-on = Cargo el { $date }
trial-invoiced-on = Facturado el { $date }
trial-plan = Plan
trial-starts-on = Inicio de la prueba
trial-ends-on = Fin de la prueba
trial-ended-on = Prueba terminada el
trial-next-plan = Plan siguiente
trial-started-subject = Su prueba de { $company } ha comenzado
trial-started-heading = Su prueba ha comenzado
trial-started-intro = Su prueba de { $plan } termina el { $date }. Después se cargarán { $amount } { $interval } en su método de pago registrado hasta que cancele.
trial-started-intro-no-amount = Su prueba de { $plan } termina el { $date }. Después empezará la facturación en su método de pago registrado hasta que cancele.
trial-after-trial = Tras su prueba
trial-charged-from = { $interval } a partir del { $date }
trial-per-month = al mes
trial-per-quarter = cada 3 meses
trial-per-half-year = cada 6 meses
trial-per-year = al año
trial-ended-subject = Su prueba de { $company } ha terminado
trial-ended-heading = Su prueba ha terminado
trial-ended-cancelled-intro = Su prueba de { $plan } terminó el { $date } y su suscripción terminó con ella. No se cobró nada.
trial-ended-switched-intro = Su prueba terminó el { $date }. Su suscripción está ahora en el plan { $plan }.
trial-ended-awaiting-payment-intro = Su prueba de { $plan } terminó el { $date }. Añada un método de pago y pague su primera factura para continuar con su suscripción.
manage-subscription = Gestionar la suscripción
view-plans = Ver planes
## Price change notice (kind price_change_notice). $plan is the plan name, $date a long localized date.
price-change-notice-subject = Los precios de { $company } cambian el { $date }
price-change-notice-heading = Sus precios van a cambiar
price-change-notice-intro = A partir del { $date }, su suscripción { $plan } se facturará con los nuevos precios.
price-change-notice-caption = Según su uso reciente, al mes, impuestos no incluidos
price-change-notice-caption-recurring = Cargos recurrentes al mes, con descuentos aplicados, impuestos no incluidos. El uso se factura según se consume.
price-change-notice-caption-quarter = Cargos recurrentes por trimestre, con descuentos aplicados, impuestos no incluidos. El uso se factura según se consume.
price-change-notice-caption-half-year = Cargos recurrentes por semestre, con descuentos aplicados, impuestos no incluidos. El uso se factura según se consume.
price-change-notice-caption-year = Cargos recurrentes por año, con descuentos aplicados, impuestos no incluidos. El uso se factura según se consume.
price-change-notice-per-unit = { $name } (por unidad)
price-change-notice-today = Hoy
price-change-notice-from = A partir del { $date }
price-change-notice-questions = ¿Tiene alguna pregunta? Responda a este correo y le ayudaremos.
price-change-notice-billing = Facturación
price-change-notice-billing-change = { $to }, en lugar de { $from }
price-change-notice-period-month = mensual
price-change-notice-period-quarter = trimestral
price-change-notice-period-half-year = semestral
price-change-notice-period-year = anual
## Rollout review (to an account owner). $rollout is the rollout's name, $count the accounts to review.
rollout-review-subject = { $count ->
    [one] Una de sus cuentas por revisar en { $rollout }
   *[other] { $count } de sus cuentas por revisar en { $rollout }
}
rollout-review-rollout = Despliegue
rollout-review-accounts = Cuentas por revisar
rollout-review-intro = Se ha programado un cambio de precios. Acepte, ajuste o mantenga cada una de sus cuentas: ninguna cambia antes de su decisión.
rollout-review-cta = Revisar mis cuentas
rollout-review-due = Decidir antes del
rollout-review-intro-keep = Se ha programado un cambio de precio. Acepta, ajusta o mantén cada una de tus cuentas antes del { $date }: las que no se decidan para entonces se quedan como están.
rollout-review-intro-accept = Se ha programado un cambio de precio. Acepta, ajusta o mantén cada una de tus cuentas antes del { $date }: las que no se decidan para entonces cambian según lo propuesto.
rollout-review-reminder-subject = { $count ->
    [one] Queda una cuenta por revisar en { $rollout } antes del { $date }
   *[other] Quedan { $count } cuentas por revisar en { $rollout } antes del { $date }
}
price-change-withdrawn-subject = El cambio de precio de { $company } del { $date } se ha cancelado
price-change-withdrawn-heading = Tus precios no cambian
price-change-withdrawn-intro = El cambio de precio anunciado para el { $date } en tu suscripción { $plan } no se aplicará. Mantienes tus precios actuales.
price-change-withdrawn-caption = Tu suscripción
price-change-withdrawn-plan = Plan
price-change-withdrawn-prices = Precios
price-change-withdrawn-unchanged = Sin cambios
