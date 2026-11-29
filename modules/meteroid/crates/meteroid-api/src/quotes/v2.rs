//! The parts of a quote the `quotes_full` gate covers: line presentation and discounts,
//! countersigners, signature level, CRM link, restricted customer actions, attached files. Core
//! applies them; writes that introduce or change them need the gate, writes that keep the stored
//! values do not.

use common_domain::ids::{AddOnId, PriceComponentId};
use meteroid_app::features::{Entitlements, QUOTES_FULL_NOT_IN_PLAN, gates};
use meteroid_grpc::meteroid::api::quotes::v1::{QuoteLineDetail, quote_line_detail::Target};
use meteroid_store::constants::Currencies;
use meteroid_store::domain::quote_document::{discount_fee, takes_discount};
use meteroid_store::domain::quotes::{
    DetailedQuote, QuoteAddOnNew, QuoteNew, QuotePriceComponentNew,
};
use meteroid_store::services::PendingMaterialization;
use meteroid_store::services::quote_lines::changes_quotes_full;
use rust_decimal::Decimal;
use tonic::Status;

use common_domain::ids::OrganizationId;

pub(crate) fn parse_discount(value: &str) -> Result<Decimal, Status> {
    let discount: Decimal = value
        .trim()
        .parse()
        .map_err(|_| Status::invalid_argument(format!("Invalid discount '{value}'")))?;
    if discount <= Decimal::ZERO || discount > Decimal::ONE_HUNDRED {
        return Err(Status::invalid_argument(
            "A line discount is a percentage above 0 and at most 100",
        ));
    }
    Ok(discount)
}

fn refuse_undiscountable(fee: &meteroid_store::domain::SubscriptionFee) -> Result<(), Status> {
    if takes_discount(fee) {
        return Ok(());
    }
    Err(Status::invalid_argument(
        "A price from events has no price of its own to discount: discount the quote with a coupon",
    ))
}

/// Applies the request's line details to the resolved lines. A discounted line bills its own
/// discounted fee, no longer the catalog price.
pub(crate) fn apply_line_details(
    details: &[QuoteLineDetail],
    components: &mut [QuotePriceComponentNew],
    add_ons: &mut [QuoteAddOnNew],
    pending_addon_materializations: &mut Vec<PendingMaterialization>,
    currency: &str,
) -> Result<(), Status> {
    let precision = u32::from(Currencies::resolve_currency_precision(currency).unwrap_or(2));

    for detail in details {
        let discount = detail
            .discount_percent
            .as_deref()
            .filter(|d| !d.trim().is_empty())
            .map(parse_discount)
            .transpose()?;
        let description = detail.description.clone().filter(|d| !d.trim().is_empty());

        match &detail.target {
            Some(Target::PriceComponentId(_) | Target::ExtraComponentName(_)) => {
                let component = components
                    .iter_mut()
                    .find(|c| match &detail.target {
                        Some(Target::PriceComponentId(id)) => c
                            .price_component_id
                            .zip(id.parse::<PriceComponentId>().ok())
                            .is_some_and(|(a, b)| a == b),
                        Some(Target::ExtraComponentName(name)) => {
                            c.price_component_id.is_none() && &c.name == name
                        }
                        _ => false,
                    })
                    .ok_or_else(|| {
                        Status::invalid_argument("A line detail targets no line of the quote")
                    })?;
                component.description = description;
                component.sort_order = detail.sort_order;
                if let Some(discount) = discount {
                    refuse_undiscountable(&component.fee)?;
                    let list = component.fee.clone();
                    component.fee = discount_fee(&list, discount, precision);
                    component.list_fee = Some(list);
                    component.discount_percent = Some(discount);
                    component.price_id = None;
                    component.is_override = true;
                }
            }
            Some(Target::AddOnId(id)) => {
                let add_on_id: AddOnId = id
                    .parse()
                    .map_err(|_| Status::invalid_argument("Invalid add_on_id"))?;
                let (index, add_on) = add_ons
                    .iter_mut()
                    .enumerate()
                    .find(|(_, a)| a.add_on_id == add_on_id)
                    .ok_or_else(|| {
                        Status::invalid_argument("A line detail targets no add-on of the quote")
                    })?;
                add_on.description = description;
                add_on.sort_order = detail.sort_order;
                if let Some(discount) = discount {
                    refuse_undiscountable(&add_on.fee)?;
                    let list = add_on.fee.clone();
                    add_on.fee = discount_fee(&list, discount, precision);
                    add_on.list_fee = Some(list);
                    add_on.discount_percent = Some(discount);
                    add_on.price_id = None;
                    pending_addon_materializations.retain(|m| m.component_index != index);
                }
            }
            None => return Err(Status::invalid_argument("A line detail needs a target")),
        }
    }
    Ok(())
}

/// Refuses a write that introduces or changes a v2 value without `quotes_full`. `stored` is the
/// quote being edited, `None` on creation; keeping the stored values stays open.
pub(crate) async fn ensure_v2_allowed(
    resolver: &dyn Entitlements,
    org: OrganizationId,
    quote: &QuoteNew,
    components: &[QuotePriceComponentNew],
    add_ons: &[QuoteAddOnNew],
    stored: Option<&DetailedQuote>,
) -> Result<(), Status> {
    meteroid_app::features::ensure_change_allowed(
        resolver,
        org,
        gates::QUOTES_FULL,
        changes_quotes_full(quote, components, add_ons, stored),
        QUOTES_FULL_NOT_IN_PLAN,
    )
    .await
}

/// Accepts a HubSpot deal id or a deal's URL (`.../record/0-3/<id>`).
pub(crate) fn parse_hubspot_deal_id(value: &str) -> Result<Option<String>, Status> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let candidate = value
        .split(['/', '?', '#'])
        .filter(|s| !s.is_empty())
        .skip_while(|s| *s != "0-3")
        .nth(1)
        .unwrap_or(value);
    if candidate.chars().all(|c| c.is_ascii_digit()) && !candidate.is_empty() {
        Ok(Some(candidate.to_string()))
    } else {
        Err(Status::invalid_argument(
            "Enter a HubSpot deal id or the link of the deal",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deal_link_gives_its_id() {
        assert_eq!(
            parse_hubspot_deal_id("https://app-eu1.hubspot.com/contacts/1234/record/0-3/98765/")
                .unwrap(),
            Some("98765".to_string())
        );
        assert_eq!(
            parse_hubspot_deal_id(" 42 ").unwrap(),
            Some("42".to_string())
        );
        assert_eq!(parse_hubspot_deal_id("").unwrap(), None);
        assert!(parse_hubspot_deal_id("not-a-deal").is_err());
    }

    /// A price from events has no price of its own to take down: its line discount is refused,
    /// never stored as a discount the subscription would not bill.
    #[test]
    fn a_line_discount_on_a_price_from_events_is_refused() {
        use meteroid_store::domain::SubscriptionFee;
        use meteroid_store::domain::enums::SubscriptionFeeBillingPeriod;
        use meteroid_store::domain::price_components::UsagePricingModel;
        let line = |model| QuotePriceComponentNew {
            name: "Processing".to_owned(),
            quote_id: common_domain::ids::QuoteId::default(),
            price_component_id: None,
            product_id: None,
            period: SubscriptionFeeBillingPeriod::Monthly,
            fee: SubscriptionFee::Usage {
                metric_id: common_domain::ids::BillableMetricId::default(),
                model,
                credit_unit: None,
            },
            is_override: false,
            price_id: None,
            example_usage_quantity: None,
            description: None,
            sort_order: 0,
            discount_percent: None,
            list_fee: None,
        };
        let discount = [QuoteLineDetail {
            target: Some(Target::ExtraComponentName("Processing".to_owned())),
            description: None,
            sort_order: 0,
            discount_percent: Some("10".to_owned()),
        }];
        let apply = |components: &mut [QuotePriceComponentNew]| {
            apply_line_details(&discount, components, &mut [], &mut Vec::new(), "EUR")
        };

        let mut dynamic = [line(UsagePricingModel::Dynamic)];
        let refused = apply(&mut dynamic).unwrap_err();
        assert_eq!(refused.code(), tonic::Code::InvalidArgument);
        assert_eq!(dynamic[0].discount_percent, None);

        let mut percentage = [line(UsagePricingModel::Percentage {
            percent: Decimal::new(29, 1),
        })];
        apply(&mut percentage).unwrap();
        assert!(matches!(
            &percentage[0].fee,
            SubscriptionFee::Usage { model: UsagePricingModel::Percentage { percent }, .. }
                if *percent == Decimal::new(261, 2)
        ));
        assert_eq!(percentage[0].discount_percent, Some(Decimal::from(10)));
    }

    #[test]
    fn a_discount_is_a_percentage() {
        assert!(parse_discount("0").is_err());
        assert!(parse_discount("100.5").is_err());
        assert_eq!(parse_discount("12.5").unwrap(), Decimal::new(125, 1));
    }
}
