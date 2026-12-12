//! The currency and plan option a subscription is sold in: which price of each charge it bills
//! (the option's cell in that currency), and that its add-ons are priced in that currency.
use crate::store::PgConn;
use common_domain::ids::{PlanOptionId, PlanVersionId, PriceComponentId, SubscriptionId, TenantId};
use diesel_models::plan_version_options::PlanVersionOptionRow;
use error_stack::Report;
use meteroid_domain::PriceComponent;
use meteroid_domain::StoreResult;
use meteroid_domain::enums::BillingPeriodEnum;
use meteroid_domain::errors::StoreError;
use meteroid_domain::plan_options::{PlanOption, PlanOptionRef};
use meteroid_domain::price_cells::{OptionPricing, currencies, resolve_option, sold_options};
use meteroid_domain::prices::{Price, Pricing};
use meteroid_domain::subscription_components::CreateSubscriptionComponents;
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub(crate) struct SubscriptionCurrency {
    pub currency: String,
    /// The plan option bought; none where no plan charge is priced from it (add-ons, quotes).
    pub option: Option<PlanOption>,
    /// Its plan bills nothing (`bills_nothing`): sold in any currency, a charge without a price
    /// in it read as an included product.
    pub free: bool,
    /// Not fixed (ADR-0028): the tenant's, the customer having none and the subscription
    /// billing nothing. The customer does not adopt it.
    pub provisional: bool,
}

/// A plan that bills nothing (`bills_nothing`), as a new subscription to it is sold.
#[derive(Clone, Debug)]
pub(crate) struct FreeSale {
    /// The tenant's currency, a customer without one is provisionally sold in.
    pub tenant_currency: String,
    /// The subscription adds a charge of its own (an add-on, an overridden or extra charge): it
    /// bills, in the plan's currency for a customer without one.
    pub adds_charge: bool,
}

fn invalid(message: String) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(message))
}

/// "<charge> has no price in <currency> for <option>", as a plan change says of another currency.
fn no_price(charge: &str, currency: &str, option: Option<&PlanOption>) -> Report<StoreError> {
    match option {
        Some(option) => invalid(format!(
            "{charge} has no price in {currency} for {}",
            option.name
        )),
        None => invalid(format!("{charge} has no price in {currency}")),
    }
}

/// `option`'s cells in `currency`.
pub(crate) fn pricing(option: &PlanOption, currency: &str) -> OptionPricing {
    OptionPricing::new(option.id, currency)
}

/// Usage and one-time prices bill on no cadence of their own.
fn cadence_free(price: &Price) -> bool {
    matches!(price.pricing, Pricing::Usage(_) | Pricing::OneTime { .. })
}

/// The options of each of `versions`, by position.
pub(crate) async fn plan_options_of(
    conn: &mut PgConn,
    tenant_id: TenantId,
    versions: &[PlanVersionId],
) -> StoreResult<HashMap<PlanVersionId, Vec<PlanOption>>> {
    let mut by_version: HashMap<PlanVersionId, Vec<PlanOption>> = HashMap::new();
    for row in PlanVersionOptionRow::list_by_plan_version_ids(conn, tenant_id, versions)
        .await
        .map_err(Into::<Report<StoreError>>::into)?
    {
        by_version
            .entry(row.plan_version_id)
            .or_default()
            .push(row.into());
    }
    for options in by_version.values_mut() {
        options.sort_by_key(|option| option.position);
    }
    Ok(by_version)
}

/// The alias of the option `asked` names in `version`, as a checkout keeps it.
pub(crate) async fn option_alias(
    conn: &mut PgConn,
    tenant_id: TenantId,
    version: PlanVersionId,
    asked: &PlanOptionRef,
) -> StoreResult<String> {
    let options = plan_options_of(conn, tenant_id, &[version])
        .await?
        .remove(&version)
        .unwrap_or_default();
    Ok(resolve_option(&options, Some(asked))?.alias.clone())
}

/// Records the option `subscription_id` now bills, as a plan change applies it.
pub(crate) async fn record_plan_option(
    conn: &mut PgConn,
    subscription_id: SubscriptionId,
    option: Option<PlanOptionId>,
) -> StoreResult<()> {
    use diesel::{ExpressionMethods, QueryDsl};
    use diesel_models::schema::subscription::dsl as s;
    diesel_async::RunQueryDsl::execute(
        diesel::update(s::subscription.filter(s::id.eq(subscription_id)))
            .set(s::plan_option_id.eq(option)),
        conn,
    )
    .await
    .map_err(|error| -> Report<StoreError> {
        meteroid_domain::errors::StoreErrorContainer::from(error).into()
    })?;
    Ok(())
}

/// The cadence each charge is asked on, as integrators chose a term before options; those removed
/// or overridden ask nothing.
pub(crate) fn asked_cadences(
    params: Option<&CreateSubscriptionComponents>,
) -> Vec<(PriceComponentId, BillingPeriodEnum)> {
    let Some(params) = params else {
        return vec![];
    };
    params
        .parameterized_components
        .iter()
        .filter(|p| {
            !params.remove_components.contains(&p.component_id)
                && !params
                    .overridden_components
                    .iter()
                    .any(|o| o.component_id == p.component_id)
        })
        .filter_map(|p| p.parameters.billing_period.map(|bp| (p.component_id, bp)))
        .collect()
}

/// Whether `option`'s cells of the charges `cadences` names bill on those cadences in `currency`.
/// A charge billed on one cadence in every option has nothing to choose: it bills on its own.
fn bills_on(
    option: &PlanOption,
    currency: &str,
    components: &[PriceComponent],
    cadences: &[(PriceComponentId, BillingPeriodEnum)],
) -> bool {
    let sold = pricing(option, currency);
    cadences.iter().all(|(id, cadence)| {
        components
            .iter()
            .find(|c| c.id == *id && !c.prices.is_empty())
            .is_none_or(|c| {
                let mut own: Vec<BillingPeriodEnum> = c
                    .prices
                    .iter()
                    .filter(|p| !cadence_free(p) && p.currency.eq_ignore_ascii_case(currency))
                    .map(|p| p.cadence)
                    .collect();
                own.sort();
                own.dedup();
                own.len() <= 1
                    || sold
                        .prices(c)
                        .iter()
                        .any(|p| cadence_free(p) || p.cadence == *cadence)
            })
    })
}

impl SubscriptionCurrency {
    pub fn new(currency: &str) -> Self {
        SubscriptionCurrency {
            currency: currency.trim().to_ascii_uppercase(),
            option: None,
            free: false,
            provisional: false,
        }
    }

    /// `currency`, the plan's charges priced from `option`'s cells.
    pub fn with_option(currency: &str, option: Option<PlanOption>) -> Self {
        SubscriptionCurrency {
            option,
            ..Self::new(currency)
        }
    }

    fn of(currency: &str, option: Option<&PlanOption>) -> Self {
        Self::with_option(currency, option.cloned())
    }

    /// A new subscription buys the option `asked`, else the one billing the `cadences` asked of
    /// its charges, else the first sold; in its customer's currency, refused when the plan does
    /// not sell it there. A customer without one buys in `currency` when it is asked (refused
    /// where the plan does not sell it), else in the plan's currency, else the first the option
    /// is sold in. A `currency` asked other than the customer's is refused. Refused for an option
    /// the plan lacks. A plan billing nothing (`free`) is sold in the customer's currency, else
    /// the one asked, else provisionally (ADR-0028).
    #[allow(clippy::too_many_arguments)]
    pub fn for_new_subscription(
        customer_currency: Option<&str>,
        currency: Option<&str>,
        plan_currency: &str,
        options: &[PlanOption],
        components: &[PriceComponent],
        asked: Option<&PlanOptionRef>,
        cadences: &[(PriceComponentId, BillingPeriodEnum)],
        free: Option<FreeSale>,
    ) -> StoreResult<Self> {
        let named = match asked {
            Some(asked) if !options.is_empty() => Some(resolve_option(options, Some(asked))?),
            Some(asked) => return Err(invalid(format!("The plan has no option {asked}"))),
            None => None,
        };
        let currency = currency.map(str::trim).filter(|c| !c.is_empty());
        if let (Some(held), Some(sent)) = (customer_currency, currency)
            && !held.trim().eq_ignore_ascii_case(sent)
        {
            return Err(invalid(format!(
                "The customer is billed in {held}: a subscription of theirs is sold in {held}, not {sent}"
            )));
        }
        // The customer's currency, else the one asked for a customer without one.
        let asked_only = customer_currency.is_none() && currency.is_some();
        let customer_currency = customer_currency.or(currency);
        if let Some(free) = free {
            let option = named.or_else(|| options.first());
            let sold = match customer_currency {
                Some(held) if free.adds_charge => Self::of(held, option),
                None if free.adds_charge => Self::of(plan_currency, option),
                // Billing nothing, it never fixes a currency, the customer's included: one set
                // and never billed stays changeable (ADR-0028).
                Some(held) => SubscriptionCurrency {
                    provisional: true,
                    ..Self::of(held, option)
                },
                None => SubscriptionCurrency {
                    provisional: true,
                    ..Self::of(&free.tenant_currency, option)
                },
            };
            return Ok(SubscriptionCurrency { free: true, ..sold });
        }
        let not_sold = |held: &str| {
            if asked_only {
                invalid(format!("The plan is not sold in {held}"))
            } else {
                invalid(format!(
                    "The customer is billed in {held}: the plan is not sold in {held}"
                ))
            }
        };
        // A plan pricing nothing per currency (legacy or extra components only) keeps its own.
        if components.iter().all(|c| c.prices.is_empty()) || options.is_empty() {
            if let Some(held) = customer_currency
                && !held.trim().eq_ignore_ascii_case(plan_currency.trim())
            {
                return Err(not_sold(held));
            }
            let option = named.or_else(|| options.first());
            return Ok(Self::of(plan_currency, option));
        }
        // A pre-currency price is in the plan's currency only.
        let legacy = components
            .iter()
            .any(|c| c.prices.is_empty() && c.legacy_pricing.is_some());
        let candidates: Vec<String> = match customer_currency {
            Some(held) => vec![held.to_owned()],
            None => std::iter::once(plan_currency.to_owned())
                .chain(currencies(components))
                .collect(),
        };
        let candidates: Vec<String> = candidates
            .into_iter()
            .map(|c| c.trim().to_ascii_uppercase())
            .filter(|c| !legacy || c.eq_ignore_ascii_case(plan_currency))
            .collect();
        if let Some(held) = customer_currency
            && candidates.is_empty()
        {
            return Err(not_sold(held));
        }

        if let Some(option) = named {
            let currency = candidates
                .iter()
                .find(|c| pricing(option, c).sells(components));
            return match (currency, customer_currency) {
                (Some(currency), _) => Ok(Self::of(currency, Some(option))),
                // A plan's only option is its default one, never shown: name the plan.
                (None, Some(held)) if options.len() == 1 => Err(not_sold(held)),
                (None, Some(held)) if asked_only => {
                    Err(invalid(format!("{} is not sold in {held}", option.name)))
                }
                (None, Some(held)) => Err(invalid(format!(
                    "The customer is billed in {held}: {} is not sold in {held}",
                    option.name
                ))),
                (None, None) => Ok(Self::of(plan_currency, Some(option))),
            };
        }
        for currency in &candidates {
            let sold = sold_options(options, components, currency);
            if let Some(option) = sold
                .into_iter()
                .find(|o| bills_on(o, currency, components, cadences))
            {
                return Ok(Self::of(currency, Some(option)));
            }
        }
        // The cadences asked are no option's: name the charge none bills on its cadence.
        if let Some((id, cadence)) = cadences.iter().find(|(id, cadence)| {
            !options.iter().any(|o| {
                candidates
                    .iter()
                    .any(|c| bills_on(o, c, components, &[(*id, *cadence)]))
            })
        }) && let Some(charge) = components.iter().find(|c| c.id == *id)
        {
            return Err(invalid(format!(
                "{} is not priced on {cadence:?} in any option of the plan",
                charge.name
            )));
        }
        if !cadences.is_empty() {
            return Err(invalid(
                "No option of the plan bills its charges on the periods asked: name the option"
                    .to_owned(),
            ));
        }
        if let Some(held) = customer_currency {
            return Err(not_sold(held));
        }
        // Sold nowhere: the plan's currency, where the charge lacking a price is named.
        Ok(Self::of(plan_currency, options.first()))
    }

    /// The prices `component` sells at: the option's cell in this currency, else every price of
    /// the currency (no option known). Refused when there is none; a charge with no price at all
    /// (included) has none to sell.
    pub fn cell(&self, component: &PriceComponent) -> StoreResult<Vec<Price>> {
        if component.prices.is_empty() {
            return Ok(Vec::new());
        }
        let prices: Vec<Price> = match &self.option {
            Some(option) => pricing(option, &self.currency)
                .prices(component)
                .into_iter()
                .cloned()
                .collect(),
            None => component
                .prices
                .iter()
                .filter(|p| p.currency.eq_ignore_ascii_case(&self.currency))
                .cloned()
                .collect(),
        };
        if prices.is_empty() && !self.free {
            return Err(no_price(
                &component.name,
                &self.currency,
                self.option.as_ref(),
            ));
        }
        Ok(prices)
    }

    /// `component` as this sale bills it: its cell (see [`Self::cell`]). On a plan billing
    /// nothing, a charge with no price in the currency, a v1 one priced in another, is read as
    /// an included product.
    pub fn sold(&self, component: &PriceComponent) -> StoreResult<PriceComponent> {
        let mut sold = component.clone();
        sold.prices = self.cell(component)?;
        if self.free && sold.prices.is_empty() {
            sold.option_prices.clear();
            if sold
                .legacy_pricing
                .as_ref()
                .is_some_and(|legacy| !legacy.currency.eq_ignore_ascii_case(&self.currency))
            {
                sold.legacy_pricing = None;
            }
        }
        Ok(sold)
    }

    /// Whether `component`, as [`Self::sold`] returns it, bills nothing of its own here.
    pub fn reads_as_included(&self, component: &PriceComponent) -> bool {
        component.is_included_only()
            || (self.free && component.prices.is_empty() && component.legacy_pricing.is_none())
    }

    /// An add-on is sold with the subscription only at a price in its currency; it bills on its
    /// own cadence.
    pub fn accept_add_on(&self, add_on: &str, price: &Price) -> StoreResult<()> {
        if price.currency.eq_ignore_ascii_case(&self.currency) {
            return Ok(());
        }
        Err(no_price(add_on, &self.currency, None))
    }

    /// `components` priced as a new subscription in this currency and option is: each one's
    /// cell; those `skip` names (removed, overridden) keep theirs.
    pub fn price_components(
        &self,
        components: &mut [PriceComponent],
        skip: impl Fn(&PriceComponentId) -> bool,
    ) -> StoreResult<()> {
        for component in components {
            if skip(&component.id) {
                continue;
            }
            *component = self.sold(component)?;
        }
        Ok(())
    }
}

/// Whether a new subscription asks a charge of its own beside its plan's: an add-on, an
/// overridden or extra charge.
pub(crate) fn adds_charge(
    components: Option<&CreateSubscriptionComponents>,
    add_ons: Option<&meteroid_domain::subscription_add_ons::CreateSubscriptionAddOns>,
) -> bool {
    add_ons.is_some_and(|add_ons| !add_ons.add_ons.is_empty())
        || components.is_some_and(|asked| {
            !asked.overridden_components.is_empty() || !asked.extra_components.is_empty()
        })
}

/// `version` as a new subscription to it is sold when it bills nothing (`bills_nothing`, its
/// `components` loaded); none when it bills.
pub(crate) async fn free_sale_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    version: PlanVersionId,
    components: &[PriceComponent],
    adds_charge: bool,
) -> StoreResult<Option<FreeSale>> {
    let has_minimum = crate::repositories::plans::load_plan_minimum(conn, version)
        .await?
        .is_some();
    if !meteroid_domain::price_components::bills_nothing(components, has_minimum) {
        return Ok(None);
    }
    let tenant_currency = diesel_models::tenants::TenantRow::find_by_id(conn, tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .reporting_currency;
    Ok(Some(FreeSale {
        tenant_currency,
        adds_charge,
    }))
}

/// The term an add-on joins a new subscription on: the one it is sold on, else the shortest
/// recurring period of its charges.
pub(crate) fn add_on_term(
    term: Option<BillingPeriodEnum>,
    components: &[meteroid_domain::SubscriptionComponentNewInternal],
) -> Option<BillingPeriodEnum> {
    term.or_else(|| {
        components
            .iter()
            .filter_map(|c| c.period.as_billing_period_opt())
            .min()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::{BaseId, PriceId, ProductId};
    use meteroid_domain::price_components::OptionPrice;
    use rust_decimal::Decimal;

    fn option(name: &str, position: i32) -> PlanOption {
        PlanOption {
            id: PlanOptionId::new(),
            plan_version_id: PlanVersionId::default(),
            name: name.to_owned(),
            alias: name.to_ascii_lowercase(),
            position,
            hidden: false,
        }
    }

    fn price(currency: &str, cadence: BillingPeriodEnum, rate: i64) -> Price {
        Price {
            id: PriceId::new(),
            product_id: ProductId::default(),
            cadence,
            currency: currency.to_owned(),
            pricing: Pricing::Rate {
                rate: Decimal::from(rate),
            },
            tenant_id: TenantId::default(),
            created_at: chrono::NaiveDateTime::default(),
            archived_at: None,
            catalog: true,
            credit_unit: None,
        }
    }

    /// A charge priced `cells` (option, price), each price linked in its option.
    fn charge(name: &str, cells: Vec<(&PlanOption, Price)>) -> PriceComponent {
        PriceComponent {
            id: PriceComponentId::new(),
            name: name.to_owned(),
            fee_structure: None,
            product_id: Some(ProductId::default()),
            option_prices: cells
                .iter()
                .map(|(o, p)| OptionPrice {
                    option_id: o.id,
                    price_id: p.id,
                })
                .collect(),
            prices: cells.into_iter().map(|(_, p)| p).collect(),
            legacy_pricing: None,
        }
    }

    #[test]
    fn a_customer_without_a_currency_buys_in_the_one_asked_and_another_is_refused() {
        let monthly = option("Monthly", 0);
        let platform = charge(
            "Platform",
            vec![
                (&monthly, price("USD", BillingPeriodEnum::Monthly, 10)),
                (&monthly, price("EUR", BillingPeriodEnum::Monthly, 9)),
            ],
        );
        let options = vec![monthly.clone()];
        let components = vec![platform];
        let sell = |customer: Option<&str>, asked: Option<&str>| {
            SubscriptionCurrency::for_new_subscription(
                customer,
                asked,
                "USD",
                &options,
                &components,
                None,
                &[],
                None,
            )
        };
        // Without a currency of its own, the one asked: EUR, not the plan's USD.
        assert_eq!(sell(None, Some("eur")).unwrap().currency, "EUR");
        // One the plan does not sell.
        let refused = sell(None, Some("GBP")).unwrap_err();
        assert!(format!("{refused:?}").contains("The plan is not sold in GBP"));
        // The customer's own needs no asking; another than it is refused.
        assert_eq!(sell(Some("EUR"), None).unwrap().currency, "EUR");
        assert_eq!(sell(Some("EUR"), Some("EUR")).unwrap().currency, "EUR");
        let other = sell(Some("EUR"), Some("USD")).unwrap_err();
        assert!(format!("{other:?}").contains("billed in EUR"));
    }

    #[test]
    fn a_customer_without_a_currency_buys_in_the_plan_currency_as_a_fallback() {
        let monthly = option("Monthly", 0);
        let annual = option("Annual", 1);
        let platform = charge(
            "Platform",
            vec![
                (&monthly, price("USD", BillingPeriodEnum::Monthly, 10)),
                (&annual, price("USD", BillingPeriodEnum::Annual, 100)),
                (&monthly, price("EUR", BillingPeriodEnum::Monthly, 9)),
            ],
        );
        let options = vec![monthly.clone(), annual.clone()];
        let components = vec![platform];
        let sold = SubscriptionCurrency::for_new_subscription(
            None,
            None,
            "USD",
            &options,
            &components,
            Some(&PlanOptionRef::Alias("annual".to_owned())),
            &[],
            None,
        )
        .unwrap();
        assert_eq!(sold.currency, "USD");
        assert_eq!(sold.option.as_ref().map(|o| o.id), Some(annual.id));
        assert_eq!(
            sold.cell(&components[0]).unwrap()[0].id,
            components[0].prices[1].id
        );

        let default = SubscriptionCurrency::for_new_subscription(
            Some("EUR"),
            None,
            "USD",
            &options,
            &components,
            None,
            &[],
            None,
        )
        .unwrap();
        assert_eq!(default.currency, "EUR");
        assert_eq!(default.option.map(|o| o.id), Some(monthly.id));

        assert!(
            SubscriptionCurrency::for_new_subscription(
                None,
                None,
                "USD",
                &options,
                &components,
                Some(&PlanOptionRef::Alias("weekly".to_owned())),
                &[],
                None,
            )
            .is_err()
        );
    }

    #[test]
    fn a_customer_is_sold_only_in_its_currency() {
        let monthly = option("Monthly", 0);
        let annual = option("Annual", 1);
        let platform = charge(
            "Platform",
            vec![
                (&monthly, price("USD", BillingPeriodEnum::Monthly, 10)),
                (&annual, price("USD", BillingPeriodEnum::Annual, 100)),
                (&monthly, price("EUR", BillingPeriodEnum::Monthly, 9)),
            ],
        );
        let options = vec![monthly, annual];
        let components = vec![platform];
        let refused = |customer: &str, asked: Option<&str>| {
            let asked = asked.map(|a| PlanOptionRef::Alias(a.to_owned()));
            SubscriptionCurrency::for_new_subscription(
                Some(customer),
                None,
                "USD",
                &options,
                &components,
                asked.as_ref(),
                &[],
                None,
            )
            .map(|sold| sold.currency)
            .unwrap_err()
            .to_string()
        };
        assert!(refused("EUR", Some("annual")).contains("Annual is not sold in EUR"));
        assert!(refused("CHF", None).contains("the plan is not sold in CHF"));

        let standard = option("Standard", 0);
        let seat = charge(
            "Seat",
            vec![(&standard, price("USD", BillingPeriodEnum::Monthly, 10))],
        );
        let only_option = SubscriptionCurrency::for_new_subscription(
            Some("EUR"),
            None,
            "USD",
            &[standard],
            &[seat],
            Some(&PlanOptionRef::Alias("standard".to_owned())),
            &[],
            None,
        )
        .map(|sold| sold.currency)
        .unwrap_err()
        .to_string();
        assert!(
            only_option.contains("the plan is not sold in EUR"),
            "a plan's only option is not named: {only_option}"
        );

        let legacy = PriceComponent {
            prices: vec![],
            option_prices: vec![],
            ..components[0].clone()
        };
        let legacy_refused = SubscriptionCurrency::for_new_subscription(
            Some("EUR"),
            None,
            "USD",
            &[],
            &[legacy],
            None,
            &[],
            None,
        );
        assert!(legacy_refused.is_err(), "a pre-currency plan sells its own");
    }

    #[test]
    fn a_cadence_asked_picks_the_option_billing_on_it() {
        let monthly = option("Monthly", 0);
        let annual = option("Annual", 1);
        let platform = charge(
            "Platform",
            vec![
                (&monthly, price("USD", BillingPeriodEnum::Monthly, 10)),
                (&annual, price("USD", BillingPeriodEnum::Annual, 100)),
            ],
        );
        let options = vec![monthly, annual.clone()];
        let id = platform.id;
        let components = vec![platform];
        let sold = SubscriptionCurrency::for_new_subscription(
            Some("USD"),
            None,
            "USD",
            &options,
            &components,
            None,
            &[(id, BillingPeriodEnum::Annual)],
            None,
        )
        .unwrap();
        assert_eq!(sold.option.map(|o| o.id), Some(annual.id));
        let refused = SubscriptionCurrency::for_new_subscription(
            Some("USD"),
            None,
            "USD",
            &options,
            &components,
            None,
            &[(id, BillingPeriodEnum::Quarterly)],
            None,
        );
        assert!(
            format!("{:?}", refused.unwrap_err()).contains("Platform"),
            "the charge is named"
        );
    }

    /// Rules: R-212
    #[test]
    fn a_plan_billing_nothing_is_sold_in_the_customer_currency_else_provisionally() {
        let monthly = option("Monthly", 0);
        let zero = charge(
            "Seats",
            vec![(&monthly, price("USD", BillingPeriodEnum::Monthly, 0))],
        );
        let options = vec![monthly.clone()];
        let components = vec![zero];
        let free = |adds_charge| {
            Some(FreeSale {
                tenant_currency: "chf".to_owned(),
                adds_charge,
            })
        };
        let sale = |customer: Option<&str>, adds_charge: bool| {
            SubscriptionCurrency::for_new_subscription(
                customer,
                None,
                "USD",
                &options,
                &components,
                None,
                &[],
                free(adds_charge),
            )
            .unwrap()
        };

        let eur = sale(Some("EUR"), false);
        assert_eq!(eur.currency, "EUR", "a plan billing nothing is sold in EUR");
        assert!(
            eur.free && eur.provisional,
            "billing nothing, it does not fix the customer's currency"
        );
        let eur_charged = sale(Some("EUR"), true);
        assert!(!eur_charged.provisional, "a charge of its own fixes it");
        assert_eq!(eur.option.as_ref().map(|o| o.id), Some(monthly.id));
        let seats = eur.sold(&components[0]).unwrap();
        assert!(eur.reads_as_included(&seats), "no EUR price: included");
        assert!(eur.cell(&components[0]).unwrap().is_empty());

        let none = sale(None, false);
        assert_eq!(none.currency, "CHF");
        assert!(none.provisional, "the tenant's, not fixed");

        let adds = sale(None, true);
        assert_eq!(adds.currency, "USD", "it bills: the plan's currency");
        assert!(!adds.provisional);

        let usd = sale(Some("USD"), false);
        let kept = usd.sold(&components[0]).unwrap();
        assert_eq!(kept.prices.len(), 1, "its zero price in USD is kept");
        assert!(!usd.reads_as_included(&kept));

        let legacy = PriceComponent {
            prices: vec![],
            option_prices: vec![],
            legacy_pricing: Some(meteroid_domain::prices::LegacyPricingData {
                fee_structure: meteroid_domain::prices::FeeStructure::Rate {},
                pricing_entries: vec![],
                currency: "USD".to_owned(),
                fee_type: meteroid_domain::price_components::FeeType::Rate { rates: vec![] },
            }),
            ..components[0].clone()
        };
        let read = eur.sold(&legacy).unwrap();
        assert!(read.legacy_pricing.is_none() && eur.reads_as_included(&read));
        assert!(
            SubscriptionCurrency::new("EUR")
                .cell(&components[0])
                .is_err(),
            "a plan that bills is refused without a price in the currency"
        );
    }
}
