//! Where a customer came from: the first touch, written once, and the motion that brought it.
use chrono::NaiveDateTime;
use common_domain::ids::{CustomerId, TenantId};
use diesel_models::customer_acquisition::CustomerAcquisitionRow;
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

/// Longest value kept per field; longer input is truncated, not refused.
pub const ACQUISITION_FIELD_MAX: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Display, EnumString, Serialize, Deserialize)]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AcquisitionMotion {
    SelfServe,
    Sales,
    Partner,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, EnumString)]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum AcquisitionCapture {
    Api,
    Checkout,
    Import,
    App,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FirstTouch {
    pub source: Option<String>,
    pub medium: Option<String>,
    pub campaign: Option<String>,
    pub content: Option<String>,
    pub term: Option<String>,
    pub landing_page: Option<String>,
    pub referrer: Option<String>,
    pub touched_at: Option<NaiveDateTime>,
}

impl FirstTouch {
    pub fn is_empty(&self) -> bool {
        self.source.is_none()
            && self.medium.is_none()
            && self.campaign.is_none()
            && self.content.is_none()
            && self.term.is_none()
            && self.landing_page.is_none()
            && self.referrer.is_none()
    }

    fn normalized(self) -> Self {
        FirstTouch {
            source: clean(self.source),
            medium: clean(self.medium),
            campaign: clean(self.campaign),
            content: clean(self.content),
            term: clean(self.term),
            landing_page: clean(self.landing_page),
            referrer: clean(self.referrer),
            touched_at: self.touched_at,
        }
    }

    /// `utm_*`, `ref` and `referrer` keys of a checkout's or link's metadata.
    pub fn from_metadata(metadata: &serde_json::Value) -> Self {
        let get = |keys: &[&str]| {
            keys.iter().find_map(|k| {
                metadata
                    .get(*k)
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
            })
        };
        FirstTouch {
            source: get(&["utm_source", "source", "ref"]),
            medium: get(&["utm_medium"]),
            campaign: get(&["utm_campaign"]),
            content: get(&["utm_content"]),
            term: get(&["utm_term"]),
            landing_page: get(&["landing_page"]),
            referrer: get(&["referrer"]),
            touched_at: None,
        }
        .normalized()
    }
}

fn clean(value: Option<String>) -> Option<String> {
    let trimmed = value?.trim().to_owned();
    if trimmed.is_empty() {
        return None;
    }
    Some(match trimmed.char_indices().nth(ACQUISITION_FIELD_MAX) {
        Some((cut, _)) => trimmed[..cut].to_owned(),
        None => trimmed,
    })
}

/// What a write carries; absent fields keep what is recorded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AcquisitionInput {
    pub touch: FirstTouch,
    pub motion: Option<AcquisitionMotion>,
    pub partner: Option<String>,
}

impl AcquisitionInput {
    pub fn is_empty(&self) -> bool {
        self.touch.is_empty() && self.motion.is_none() && self.partner.is_none()
    }

    pub fn into_row(
        self,
        tenant_id: TenantId,
        customer_id: CustomerId,
        via: AcquisitionCapture,
        now: NaiveDateTime,
    ) -> CustomerAcquisitionRow {
        let touch = self.touch.normalized();
        CustomerAcquisitionRow {
            customer_id,
            tenant_id,
            touched_at: if touch.is_empty() {
                None
            } else {
                Some(touch.touched_at.unwrap_or(now))
            },
            source: touch.source,
            medium: touch.medium,
            campaign: touch.campaign,
            content: touch.content,
            term: touch.term,
            landing_page: touch.landing_page,
            referrer: touch.referrer,
            motion: self.motion.map(|m| m.to_string()),
            partner: clean(self.partner),
            captured_via: via.to_string(),
            created_at: now,
            updated_at: now,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomerAcquisition {
    pub customer_id: CustomerId,
    pub touch: FirstTouch,
    pub motion: Option<AcquisitionMotion>,
    pub partner: Option<String>,
    pub captured_via: AcquisitionCapture,
    pub updated_at: NaiveDateTime,
}

impl From<CustomerAcquisitionRow> for CustomerAcquisition {
    fn from(row: CustomerAcquisitionRow) -> Self {
        CustomerAcquisition {
            customer_id: row.customer_id,
            touch: FirstTouch {
                source: row.source,
                medium: row.medium,
                campaign: row.campaign,
                content: row.content,
                term: row.term,
                landing_page: row.landing_page,
                referrer: row.referrer,
                touched_at: row.touched_at,
            },
            motion: row.motion.and_then(|m| m.parse().ok()),
            partner: row.partner,
            captured_via: row.captured_via.parse().unwrap_or(AcquisitionCapture::Api),
            updated_at: row.updated_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::BaseId;

    #[test]
    fn metadata_reads_utm_keys_and_drops_blanks() {
        let touch = FirstTouch::from_metadata(&serde_json::json!({
            "utm_source": " google ", "utm_campaign": "q4", "utm_medium": "", "other": "x"
        }));
        assert_eq!(touch.source.as_deref(), Some("google"));
        assert_eq!(touch.campaign.as_deref(), Some("q4"));
        assert_eq!(touch.medium, None);
    }

    #[test]
    fn long_values_are_truncated_on_a_char_boundary() {
        let long = "é".repeat(ACQUISITION_FIELD_MAX + 10);
        let cut = clean(Some(long)).unwrap();
        assert_eq!(cut.chars().count(), ACQUISITION_FIELD_MAX);
    }

    #[test]
    fn a_touch_without_a_date_is_dated_now() {
        let now = chrono::NaiveDate::from_ymd_opt(2026, 1, 2)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();
        let input = AcquisitionInput {
            touch: FirstTouch {
                source: Some("ads".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let row = input.into_row(
            TenantId::new(),
            CustomerId::new(),
            AcquisitionCapture::Api,
            now,
        );
        assert_eq!(row.touched_at, Some(now));
        assert_eq!(row.captured_via, "API");
    }
}
