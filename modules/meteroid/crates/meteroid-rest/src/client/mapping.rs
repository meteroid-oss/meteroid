use crate::client::model::{ClientCustomer, ClientPlanRef, ClientSubscription};
use crate::v2::subscriptions::model::SubscriptionSummary;
use meteroid_domain as domain;

pub fn customer_to_client(customer: domain::Customer) -> ClientCustomer {
    ClientCustomer {
        id: customer.id,
        alias: customer.alias.clone(),
        external_id: customer.alias,
        kind: customer.customer_type.into(),
        name: customer.name,
        first_name: customer.first_name,
        last_name: customer.last_name,
        billing_email: customer.billing_email.clone(),
        email: customer.billing_email,
        currency: customer.currency,
    }
}

/// v2's summary of the subscription, with the flat fields v2.3.3 read from its row.
pub fn subscription_to_client(
    summary: SubscriptionSummary,
    listed: domain::Subscription,
) -> ClientSubscription {
    ClientSubscription {
        id: summary.id,
        plan: ClientPlanRef {
            code: summary.plan.code,
            name: listed.plan_name.clone(),
            version: summary.plan.version.unwrap_or_default(),
            option: summary.plan.option,
        },
        status: listed.status.into(),
        currency: summary.currency,
        period: summary.period,
        dates: summary.dates,
        current_period: summary.current_period,
        trial: summary.trial,
        plan_id: listed.plan_id,
        plan_name: listed.plan_name,
        plan_version: listed.version,
        billing_period: Some(listed.period.into()),
        start_date: listed.start_date,
        end_date: listed.end_date,
        current_period_start: listed.current_period_start,
        current_period_end: listed.current_period_end,
    }
}
