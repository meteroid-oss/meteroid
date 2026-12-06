//! What a schedule bills before anything is stored: a subscription to the plan version created
//! with its phases, written and projected by the billing core in a transaction rolled back, as a
//! quote's contract value is (R-193, R-165).
use chrono::{Months, NaiveDate};
use common_domain::ids::{BaseId, CustomerId, PlanVersionId, TenantId};
use error_stack::Report;
use scoped_futures::ScopedFutureExt;

use crate::services::ServicesEdge;
use crate::services::quote_value::contract_value;
use meteroid_domain::StoreResult;
use meteroid_domain::constants::Currencies;
use meteroid_domain::entity_activity::Actor;
use meteroid_domain::enums::SubscriptionActivationCondition;
use meteroid_domain::errors::StoreError;
use meteroid_domain::quotes::QuoteContractValue;
use meteroid_domain::timeline::ProjectedInvoice;
use meteroid_domain::trial_offers::PlanPhaseTemplate;
use meteroid_domain::{CreateSubscription, SubscriptionNew};

const MAX_MONTHS: u32 = 120;

pub struct ScheduleAsk {
    pub plan_version_id: PlanVersionId,
    pub phases: Vec<PlanPhaseTemplate>,
    /// None: the version's.
    pub currency: Option<String>,
    /// The option bought, by alias; none: the default.
    pub option: Option<String>,
    /// None: a customer of the currency, made for the preview.
    pub customer_id: Option<CustomerId>,
    /// None: today.
    pub start_date: Option<NaiveDate>,
    /// None: the last phase's offset plus 12.
    pub months: Option<u32>,
    /// None: the billing start's day.
    pub billing_day_anchor: Option<u16>,
    /// A quote whose customer, currency, option, billing start and anchor fill those left unset.
    pub quote_id: Option<common_domain::ids::QuoteId>,
}

pub struct ScheduleValue {
    pub currency: String,
    pub value: QuoteContractValue,
    /// When each phase asked starts, in their order.
    pub phase_starts: Vec<NaiveDate>,
    pub invoices: Vec<ProjectedInvoice>,
}

fn invalid(message: impl Into<String>) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(message.into()))
}

impl ServicesEdge {
    pub async fn value_schedule(
        &self,
        tenant_id: TenantId,
        ask: ScheduleAsk,
    ) -> StoreResult<ScheduleValue> {
        let mut ask = ask;
        if let Some(quote_id) = ask.quote_id {
            use crate::repositories::QuotesInterface;
            let quote = self
                .store
                .get_detailed_quote_by_id(tenant_id, quote_id)
                .await?
                .quote;
            ask.customer_id = ask.customer_id.or(Some(quote.customer_id));
            ask.currency = ask.currency.or(Some(quote.currency));
            ask.option = ask.option.or(quote.plan_option);
            ask.start_date = ask.start_date.or(quote.billing_start_date);
            ask.billing_day_anchor = ask
                .billing_day_anchor
                .or(quote.billing_day_anchor.and_then(|d| u16::try_from(d).ok()));
        }
        let today = common_clock::now().date_naive();
        let start = ask.start_date.unwrap_or(today);
        let last = ask
            .phases
            .iter()
            .map(|phase| phase.offset_months)
            .max()
            .unwrap_or(0);
        let months = ask.months.unwrap_or(last + 12).clamp(1, MAX_MONTHS);
        let until = start
            .checked_add_months(Months::new(months))
            .ok_or_else(|| invalid("the schedule ends out of range"))?;
        let mut conn = self.store.get_conn().await?;
        let currency = match ask.currency.clone() {
            Some(currency) => currency,
            None => {
                diesel_models::plan_versions::PlanVersionRow::find_by_id_and_tenant_id(
                    &mut conn,
                    ask.plan_version_id,
                    tenant_id,
                )
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .currency
            }
        };
        let precision = Currencies::resolve_currency_precision(&currency)
            .ok_or_else(|| invalid(format!("Unknown currency {currency}")))?;

        let mut valued = None;
        let rolled_back = self
            .store
            .transaction_with(&mut conn, |conn| {
                let valued = &mut valued;
                let ask = &ask;
                let currency = &currency;
                async move {
                    let customer_id = match ask.customer_id {
                        Some(customer_id) => customer_id,
                        None => preview_customer_tx(conn, tenant_id, currency).await?,
                    };
                    let create = CreateSubscription {
                        currency: None,
                        portal: None,
                        subscription: SubscriptionNew {
                            billing_day_anchor: ask.billing_day_anchor,
                            ..subscription_of(customer_id, ask.plan_version_id, start)
                        },
                        option: ask
                            .option
                            .clone()
                            .map(meteroid_domain::plan_options::PlanOptionRef::Alias),
                        price_components: None,
                        add_ons: None,
                        coupons: None,
                        entitlements: Vec::new(),
                        minimum_override: None,
                        drop_minimum: false,
                        // It sells the plan alone: the fees a phase prices besides it are not here.
                        phases: Some(
                            ask.phases
                                .iter()
                                .cloned()
                                .map(|mut phase| {
                                    phase.terms.components.retain(|c| c.start_fee.is_none());
                                    phase
                                })
                                .collect(),
                        ),
                        term: meteroid_domain::CreationTerm::None,
                    };
                    let created = self
                        .insert_subscription_batch_as_tx(
                            Actor::System,
                            conn,
                            vec![create],
                            tenant_id,
                            true,
                        )
                        .await?;
                    let subscription_id = created
                        .first()
                        .map(|sub| sub.id)
                        .ok_or_else(|| Report::new(StoreError::InsertError))?;
                    let projection = crate::services::timeline::value_tx(
                        conn,
                        tenant_id,
                        subscription_id,
                        start,
                        until,
                    )
                    .await?;
                    let written = crate::services::subscriptions::phases::list_phases_tx(
                        conn,
                        tenant_id,
                        subscription_id,
                    )
                    .await?
                    .into_iter()
                    .map(|phase| phase.start_date)
                    .filter(|day| *day > start)
                    .collect::<Vec<_>>();
                    *valued = Some((projection, written));
                    Err::<(), _>(Report::new(StoreError::FailedPrecondition(
                        "a schedule's preview is rolled back".into(),
                    )))
                }
                .scope_boxed()
            })
            .await;
        let (projection, written) = match (valued, rolled_back) {
            (Some(valued), _) => valued,
            (None, Err(error)) => return Err(error),
            (None, Ok(())) => {
                return Err(Report::new(StoreError::FailedPrecondition(
                    "a schedule's preview was not rolled back".into(),
                )));
            }
        };
        let mut written = written.into_iter();
        let phase_starts: Vec<NaiveDate> = ask
            .phases
            .iter()
            .map(|phase| match phase.offset_months {
                0 => start,
                offset => written.next().unwrap_or_else(|| {
                    start
                        .checked_add_months(Months::new(offset))
                        .unwrap_or(start)
                }),
            })
            .collect();
        let value = contract_value(
            &projection,
            start,
            until,
            None,
            months,
            &phase_starts,
            precision,
        );
        Ok(ScheduleValue {
            currency,
            value,
            phase_starts,
            invoices: projection
                .invoices
                .into_iter()
                .filter(|invoice| invoice.on >= start && invoice.on < until)
                .collect(),
        })
    }
}

fn subscription_of(
    customer_id: CustomerId,
    plan_version_id: PlanVersionId,
    start: NaiveDate,
) -> SubscriptionNew {
    SubscriptionNew {
        customer_id,
        plan_version_id,
        net_terms: None,
        invoice_memo: None,
        start_date: start,
        end_date: None,
        billing_start_date: None,
        activation_condition: SubscriptionActivationCondition::OnStart,
        offer: meteroid_domain::offers::OfferRequest::None,
        trial: meteroid_domain::trials::TrialRequest::None,
        billing_day_anchor: None,
        payment_methods_config: None,
        auto_advance_invoices: true,
        charge_automatically: false,
        purchase_order: None,
        backdate_invoices: false,
        skip_checkout_session: true,
        skip_past_invoices: false,
        custom_properties: serde_json::Value::Null,
        external_id: None,
        resource_id: None,
    }
}

/// A customer billed in `currency` by the default invoicing entity, for a preview rolled back.
async fn preview_customer_tx(
    conn: &mut crate::store::PgConn,
    tenant_id: TenantId,
    currency: &str,
) -> StoreResult<CustomerId> {
    let entity =
        diesel_models::invoicing_entities::InvoicingEntityRow::get_default_invoicing_entity_for_tenant(
            conn, tenant_id,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    let row = diesel_models::customers::CustomerRowNew {
        id: CustomerId::new(),
        name: "Schedule preview".to_string(),
        tenant_id,
        alias: None,
        phone: None,
        currency: Some(currency.to_string()),
        billing_address: None,
        shipping_address: None,
        invoicing_entity_id: entity.id,
        created_at: None,
        billing_email: None,
        current_payment_method_id: None,
        vat_number: None,
        invoicing_emails: Vec::new(),
        tax_status: diesel_models::enums::CustomerTaxStatusEnum::Taxable,
        exemption_reason: None,
        custom_taxes: serde_json::json!([]),
        vat_number_format_valid: false,
        connected_account_id: None,
        vat_number_validation_status: None,
        custom_properties: serde_json::json!({}),
        legal_number: None,
        preferred_locales: Vec::new(),
        customer_type: diesel_models::enums::CustomerTypeEnum::Company,
        first_name: None,
        last_name: None,
        buyer_reference: None,
        electronic_address_scheme: None,
        electronic_address: None,
    }
    .insert(conn)
    .await
    .map_err(Into::<Report<StoreError>>::into)?;
    Ok(row.id)
}
