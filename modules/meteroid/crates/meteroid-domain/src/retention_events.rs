//! Outbox payload of a finished portal cancel flow (EE retention module). The id derives from the
//! session, so a session announces its outcome once.
use chrono::{DateTime, NaiveDate, Utc};
use common_domain::ids::{
    BaseId, CustomerId, EventId, RetentionSessionId, SubscriptionId, TenantId,
};
use serde::{Deserialize, Serialize};
use serde_with::skip_serializing_none;
use uuid::Uuid;

const EVENT_NAMESPACE: Uuid = Uuid::from_u128(0x3b6e_92d4_51a7_4c0f_8e29_d71a_04f6_c83b);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RetentionOutcome {
    Saved,
    ContactRequested,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RetentionOfferKind {
    Coupon,
    PlanChange,
    Contact,
    /// An older worker fails to read it and leaves the event to be retried by a newer one.
    CatalogOffer,
}

#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RetentionSessionEvent {
    pub id: EventId,
    pub tenant_id: TenantId,
    pub session_id: RetentionSessionId,
    pub customer_id: CustomerId,
    pub subscription_id: SubscriptionId,
    pub outcome: RetentionOutcome,
    pub reason: Option<String>,
    pub comment: Option<String>,
    /// The offer accepted, or the one declined before cancelling.
    pub offer_kind: Option<RetentionOfferKind>,
    pub offer_title: Option<String>,
    /// When the accepted offer or the cancellation takes effect.
    pub effective_date: Option<NaiveDate>,
    pub completed_at: DateTime<Utc>,
}

impl RetentionSessionEvent {
    pub const ROUTING_KEY: &'static str = "retention.session_completed";

    pub fn event_id(session_id: RetentionSessionId) -> EventId {
        EventId::from(Uuid::new_v5(
            &EVENT_NAMESPACE,
            session_id.as_uuid().as_bytes(),
        ))
    }
}

/// A customer took the cancel flow's contact offer: the subscription is kept, the team is to reach
/// out. Published beside the session's `retention.session_completed`.
#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RetentionContactRequestedEvent {
    pub id: EventId,
    pub tenant_id: TenantId,
    pub session_id: RetentionSessionId,
    pub customer_id: CustomerId,
    pub subscription_id: SubscriptionId,
    pub reason: Option<String>,
    pub comment: Option<String>,
    pub offer_title: Option<String>,
    /// The subscription's MRR when the contact was requested, in minor units of `currency`.
    pub mrr_cents: i64,
    pub currency: String,
    pub requested_at: DateTime<Utc>,
}

impl RetentionContactRequestedEvent {
    pub const ROUTING_KEY: &'static str = "retention.contact_requested";

    pub fn event_id(session_id: RetentionSessionId) -> EventId {
        EventId::from(Uuid::new_v5(
            &EVENT_NAMESPACE,
            &[
                b"contact_requested:".as_slice(),
                session_id.as_uuid().as_bytes(),
            ]
            .concat(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_announces_its_contact_request_once_under_its_own_id() {
        let session_id = RetentionSessionId::new();
        let id = RetentionContactRequestedEvent::event_id(session_id);
        assert_eq!(id, RetentionContactRequestedEvent::event_id(session_id));
        assert_ne!(id, RetentionSessionEvent::event_id(session_id));
        assert_ne!(
            id,
            RetentionContactRequestedEvent::event_id(RetentionSessionId::new())
        );
    }

    #[test]
    fn a_contact_request_reads_back_as_written() {
        let session_id = RetentionSessionId::new();
        let event = RetentionContactRequestedEvent {
            id: RetentionContactRequestedEvent::event_id(session_id),
            tenant_id: TenantId::new(),
            session_id,
            customer_id: CustomerId::new(),
            subscription_id: SubscriptionId::new(),
            reason: Some("Too expensive".to_owned()),
            comment: None,
            offer_title: Some("Talk to us".to_owned()),
            mrr_cents: 4_900,
            currency: "EUR".to_owned(),
            requested_at: DateTime::<Utc>::default(),
        };
        let json = serde_json::to_value(&event).unwrap();
        assert!(json.get("comment").is_none(), "{json}");
        let read: RetentionContactRequestedEvent = serde_json::from_value(json).unwrap();
        assert_eq!(read.id, event.id);
        assert_eq!(read.reason.as_deref(), Some("Too expensive"));
        assert_eq!(read.offer_title.as_deref(), Some("Talk to us"));
        assert_eq!((read.mrr_cents, read.currency.as_str()), (4_900, "EUR"));
    }

    #[test]
    fn a_catalog_offer_kind_reads_back_as_written() {
        let json = serde_json::to_value(RetentionOfferKind::CatalogOffer).unwrap();
        assert_eq!(json, "CATALOG_OFFER");
        let read: RetentionOfferKind = serde_json::from_value(json).unwrap();
        assert_eq!(read, RetentionOfferKind::CatalogOffer);
    }
}
