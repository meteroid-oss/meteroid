use common_domain::einvoicing::ElectronicAddress as DomainElectronicAddress;
use meteroid_app::errors::RestApiError;
use utoipa::ToSchema;

/// BT-34 / BT-49 — where a party receives e-invoices.
#[derive(Clone, Debug, PartialEq, Eq, ToSchema, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ElectronicAddress {
    /// CEF EAS scheme: `0225` for the French e-invoicing directory, `0088` for a GLN,
    /// `EM` for an email.
    #[schema(example = "0225")]
    pub scheme: String,
    /// The address under the scheme. For `0225`: the SIREN, optionally followed by
    /// `_`-separated parts such as a SIRET and a routing code.
    #[schema(example = "552100554_55210055400013")]
    pub value: String,
}

impl From<DomainElectronicAddress> for ElectronicAddress {
    fn from(address: DomainElectronicAddress) -> Self {
        Self {
            scheme: address.scheme().to_owned(),
            value: address.value().to_owned(),
        }
    }
}

impl ElectronicAddress {
    /// An empty scheme and value is no address, which is how a patch clears one.
    pub fn to_domain(&self) -> Result<Option<DomainElectronicAddress>, RestApiError> {
        DomainElectronicAddress::parse_optional(Some(&self.scheme), Some(&self.value))
            .map_err(|e| RestApiError::InvalidInput(format!("electronic_address: {e}")))
    }

    pub fn optional_to_domain(
        address: Option<&Self>,
    ) -> Result<Option<DomainElectronicAddress>, RestApiError> {
        address
            .map(Self::to_domain)
            .transpose()
            .map(Option::flatten)
    }
}
