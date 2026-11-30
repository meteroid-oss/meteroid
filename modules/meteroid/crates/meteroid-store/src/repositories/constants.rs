use crate::store::StoreInternal;
use common_domain::country::CountryCode;
use meteroid_domain::StoreResult;

impl StoreInternal {
    pub fn get_currency_from_country(&self, country: &CountryCode) -> StoreResult<String> {
        meteroid_domain::utils::currency::get_currency_from_country(country)
    }
}
