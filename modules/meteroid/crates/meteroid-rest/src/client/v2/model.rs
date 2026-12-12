//! The client API v2's resources: projections of what API v2 reads, less what only the merchant
//! reads (custom properties, MRR, invoicing, tax setup, internal notes), so none of it reaches a
//! browser through a shared struct.
use crate::v2::charges::Cadence;
use crate::v2::customers::model::CustomerKind;
use crate::v2::documents::{
    DocumentCoupon, DocumentCustomer, DocumentFiles, DocumentLine, DocumentTax,
};
use crate::v2::invoices::model::{Invoice as ServerInvoice, InvoiceStatus, PaymentStatus};
use crate::v2::refs::{PlanRef, SubscriptionRef};
use crate::v2::subscriptions::model::{
    Cancellation as ServerCancellation, CurrentPeriod, Dates, PortalAccess, PortalActions,
    QuantityState, ScheduledChange, ScheduledChangeType, SubscribedAddOn,
    Subscription as ServerSubscription, SubscriptionStatus, SubscriptionSummary, SubscriptionTrial,
};
use chrono::NaiveDate;
use common_domain::ids::{CustomerId, InvoiceId, ScheduledEventId, SubscriptionId, string_serde};
use meteroid_domain as domain;
use meteroid_rest_common::datetime::ApiDateTime;
use serde::Serialize;
use std::collections::BTreeMap;
use utoipa::ToSchema;

/// The customer the token was minted for.
#[derive(Serialize, ToSchema, Debug, Clone)]
#[schema(as = Customer)]
pub struct ClientCustomer {
    /// The customer's id, `cus_…`.
    #[serde(serialize_with = "string_serde::serialize")]
    #[schema(value_type = String)]
    pub id: CustomerId,
    /// The merchant's own id of the customer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(rename = "type")]
    pub kind: CustomerKind,
    /// A company's name, or a person's full name.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_name: Option<String>,
    /// The billing email.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// What the customer is billed in (ISO 4217); absent until its first subscription, invoice
    /// or wallet credit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
}

impl From<domain::Customer> for ClientCustomer {
    fn from(customer: domain::Customer) -> Self {
        Self {
            id: customer.id,
            external_id: customer.alias,
            kind: customer.customer_type.into(),
            name: customer.name,
            first_name: customer.first_name,
            last_name: customer.last_name,
            email: customer.billing_email,
            currency: customer.currency,
        }
    }
}

/// What the customer may change of a subscription themselves, as its portal policy allows:
/// `allowed`, `ask_team` (shown, the request goes to the merchant) or `hidden`.
#[derive(Serialize, ToSchema, Debug, Clone)]
#[schema(as = SubscriptionActions)]
pub struct ClientSubscriptionActions {
    pub upgrade: PortalAccess,
    pub downgrade: PortalAccess,
    pub switch_option: PortalAccess,
    pub add_seats: PortalAccess,
    pub remove_seats: PortalAccess,
    pub change_levels: PortalAccess,
    pub buy_add_ons: PortalAccess,
    pub remove_add_ons: PortalAccess,
    pub cancel: PortalAccess,
}

impl From<PortalActions> for ClientSubscriptionActions {
    fn from(actions: PortalActions) -> Self {
        let access = |access: Option<PortalAccess>| access.unwrap_or(PortalAccess::Hidden);
        Self {
            upgrade: access(actions.upgrade),
            downgrade: access(actions.downgrade),
            switch_option: access(actions.switch_option),
            add_seats: access(actions.add_seats),
            remove_seats: access(actions.remove_seats),
            change_levels: access(actions.change_levels),
            buy_add_ons: access(actions.buy_add_ons),
            remove_add_ons: access(actions.remove_add_ons),
            cancel: access(actions.cancel),
        }
    }
}

/// A cancellation waiting for its date. The merchant's reason shows only when the customer gave
/// it.
#[derive(Serialize, ToSchema, Debug, Clone)]
#[schema(as = SubscriptionCancellation)]
pub struct ClientCancellation {
    pub effective_date: NaiveDate,
    /// The reason the customer gave.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub initiated_by_customer: bool,
}

impl From<ServerCancellation> for ClientCancellation {
    fn from(cancellation: ServerCancellation) -> Self {
        Self {
            effective_date: cancellation.effective_date,
            reason: cancellation
                .reason
                .filter(|_| cancellation.initiated_by_customer),
            initiated_by_customer: cancellation.initiated_by_customer,
        }
    }
}

/// A change waiting for its date: a plan change, a cancellation, an amendment or a phase.
#[derive(Serialize, ToSchema, Debug, Clone)]
#[schema(as = SubscriptionScheduledChange)]
pub struct ClientScheduledChange {
    #[serde(serialize_with = "string_serde::serialize")]
    #[schema(value_type = String)]
    pub id: ScheduledEventId,
    #[serde(rename = "type")]
    pub kind: ScheduledChangeType,
    pub effective_date: NaiveDate,
    /// The plan a plan change moves to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<PlanRef>,
    pub initiated_by_customer: bool,
}

impl From<ScheduledChange> for ClientScheduledChange {
    fn from(change: ScheduledChange) -> Self {
        Self {
            id: change.id,
            kind: change.kind,
            effective_date: change.effective_date,
            plan: change.plan,
            initiated_by_customer: change.initiated_by_customer,
        }
    }
}

/// A subscription of the customer. A list reads what the subscription itself holds; a single
/// read adds its quantities, add-ons, schedule, cancellation and what the customer may change.
#[derive(Serialize, ToSchema, Debug, Clone)]
#[schema(as = Subscription)]
pub struct ClientSubscription {
    /// The subscription's id, `sub_…`.
    #[serde(serialize_with = "string_serde::serialize")]
    #[schema(value_type = String)]
    pub id: SubscriptionId,
    /// The plan, with the version and option it is on.
    pub plan: PlanRef,
    /// The plan's name.
    pub plan_name: String,
    pub status: SubscriptionStatus,
    /// What it is billed in (ISO 4217).
    pub currency: String,
    /// How often it renews.
    pub cadence: Cadence,
    pub dates: Dates,
    pub current_period: CurrentPeriod,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trial: Option<SubscriptionTrial>,
    /// Its prices are quoted tax included.
    pub tax_inclusive: bool,
    /// The managed quantities it holds (seats), by code. Single read only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quantities: Option<BTreeMap<String, QuantityState>>,
    /// The add-ons it holds. Single read only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub add_ons: Option<Vec<SubscribedAddOn>>,
    /// The changes waiting for their date, soonest first. Single read only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule: Option<Vec<ClientScheduledChange>>,
    /// The cancellation waiting for its date. Single read only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cancellation: Option<ClientCancellation>,
    /// What the customer may change themselves. Single read only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actions: Option<ClientSubscriptionActions>,
}

impl ClientSubscription {
    pub fn summary(summary: SubscriptionSummary, plan_name: String) -> Self {
        Self {
            id: summary.id,
            plan: summary.plan,
            plan_name,
            status: summary.status,
            currency: summary.currency,
            cadence: summary.period,
            dates: summary.dates,
            current_period: summary.current_period,
            trial: summary.trial,
            tax_inclusive: summary.tax_inclusive,
            quantities: None,
            add_ons: None,
            schedule: None,
            cancellation: None,
            actions: None,
        }
    }

    pub fn whole(
        subscription: ServerSubscription,
        plan_name: String,
        actions: PortalActions,
    ) -> Self {
        Self {
            quantities: Some(subscription.quantities),
            add_ons: Some(subscription.add_ons),
            schedule: Some(subscription.schedule.into_iter().map(Into::into).collect()),
            cancellation: subscription.cancellation.map(Into::into),
            actions: Some(actions.into()),
            ..Self::summary(subscription.summary, plan_name)
        }
    }
}

#[derive(Serialize, ToSchema, Debug, Clone)]
#[schema(as = SubscriptionList)]
pub struct ClientSubscriptionList {
    pub data: Vec<ClientSubscription>,
    /// Pass it as `after` for the next page; null on the last.
    #[schema(required)]
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

/// An invoice issued to the customer. Amounts are integers in minor units.
#[derive(Serialize, ToSchema, Debug, Clone)]
#[schema(as = Invoice)]
pub struct ClientInvoice {
    /// The invoice's id, `inv_…`.
    #[serde(serialize_with = "string_serde::serialize")]
    #[schema(value_type = String)]
    pub id: InvoiceId,
    /// Its number as printed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
    pub status: InvoiceStatus,
    /// The customer as the invoice prints it.
    pub customer_details: DocumentCustomer,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subscription: Option<SubscriptionRef>,
    pub currency: String,
    pub invoice_date: NaiveDate,
    pub period_start: NaiveDate,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period_end: Option<NaiveDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due_date: Option<NaiveDate>,
    pub tax_inclusive: bool,
    pub subtotal: i64,
    pub discount: i64,
    pub tax: i64,
    pub total: i64,
    pub applied_credits: i64,
    pub amount_due: i64,
    pub amount_paid: i64,
    pub payment_status: PaymentStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paid_at: Option<ApiDateTime>,
    /// Its lines as billed. Single read only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<Vec<DocumentLine>>,
    pub taxes: Vec<DocumentTax>,
    pub coupons: Vec<DocumentCoupon>,
    /// Which files are ready: the PDF at `GET /invoices/{id}/pdf`.
    pub files: DocumentFiles,
    /// A note printed on the invoice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
    /// The payment reference a transfer quotes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purchase_order: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finalized_at: Option<ApiDateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voided_at: Option<ApiDateTime>,
}

impl From<ServerInvoice> for ClientInvoice {
    fn from(invoice: ServerInvoice) -> Self {
        Self {
            id: invoice.id,
            number: invoice.number,
            status: invoice.status,
            customer_details: invoice.customer_details,
            subscription: invoice.subscription,
            currency: invoice.currency,
            invoice_date: invoice.invoice_date,
            period_start: invoice.period_start,
            period_end: invoice.period_end,
            due_date: invoice.due_date,
            tax_inclusive: invoice.tax_inclusive,
            subtotal: invoice.subtotal,
            discount: invoice.discount,
            tax: invoice.tax,
            total: invoice.total,
            applied_credits: invoice.applied_credits,
            amount_due: invoice.amount_due,
            amount_paid: invoice.amount_paid,
            payment_status: invoice.payment_status,
            paid_at: invoice.paid_at,
            lines: invoice.lines,
            taxes: invoice.taxes,
            coupons: invoice.coupons,
            files: invoice.files,
            memo: invoice.memo,
            reference: invoice.reference,
            purchase_order: invoice.purchase_order,
            finalized_at: invoice.finalized_at,
            voided_at: invoice.voided_at,
        }
    }
}

#[derive(Serialize, ToSchema, Debug, Clone)]
#[schema(as = InvoiceList)]
pub struct ClientInvoiceList {
    pub data: Vec<ClientInvoice>,
    /// Pass it as `after` for the next page; null on the last.
    #[schema(required)]
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

/// Where the customer pays an invoice: the hosted payment page.
#[derive(Serialize, ToSchema, Debug, Clone)]
#[schema(as = InvoicePaymentLink)]
pub struct ClientInvoicePaymentLink {
    pub url: String,
}

/// Where a card of a pricing page stands for the customer reading it.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CardEligibility {
    /// The plan the customer is on.
    Current,
    /// Higher on the ladder than the customer's plan.
    Upgrade,
    /// Lower on the ladder than the customer's plan.
    Downgrade,
}
