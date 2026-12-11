use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common_domain::ids::{BaseId, EntityActivityId, InvoicingEntityId};
use meteroid_domain::entity_activity::EntityType;
use meteroid_grpc::meteroid::api::activity::v1::SentEmailAttachment as ProtoSentEmailAttachment;
use meteroid_grpc::meteroid::api::customeremails::v1 as server;
use meteroid_store::repositories::customer_emails::{
    SentEmailCursor, SentEmailSummary, SkippedEmailSummary,
};
use std::str::FromStr;
use tonic::Status;
use uuid::Uuid;

use meteroid_app::conversions::ProtoConv;
pub use meteroid_grpc_mapping::customeremails::{
    copy_from_proto, kind_from_proto, kind_to_i32, settings_to_proto,
};

pub fn entity_id_from_proto(raw: &str) -> Result<InvoicingEntityId, Status> {
    InvoicingEntityId::from_proto(raw)
}

pub fn summary_to_proto(
    s: SentEmailSummary,
    entity_label: Option<String>,
    customer_name: Option<String>,
) -> server::SentEmailSummary {
    let entity_id = EntityType::from_str(&s.entity_type)
        .map(|t| t.id_as_proto(s.entity_id))
        .unwrap_or_else(|_| s.entity_id.to_string());
    server::SentEmailSummary {
        id: s.id.as_proto(),
        sent_at: s.sent_at.as_proto(),
        kind: kind_to_i32(s.kind),
        subject: s.subject,
        recipients: s.recipients,
        locale: s.locale,
        entity_type: s.entity_type,
        entity_id,
        entity_label,
        customer_id: s.customer_id.map(|c| c.as_proto()),
        customer_name,
        resent_from: s.resent_from.map(|r| r.as_proto()),
    }
}

pub fn skipped_summary_to_proto(
    s: SkippedEmailSummary,
    entity_label: Option<String>,
    customer_name: Option<String>,
) -> server::SkippedEmailSummary {
    let entity_id = EntityType::from_str(&s.entity_type)
        .map(|t| t.id_as_proto(s.entity_id))
        .unwrap_or_else(|_| s.entity_id.to_string());
    server::SkippedEmailSummary {
        id: s.id.as_proto(),
        skipped_at: s.skipped_at.as_proto(),
        kind: kind_to_i32(s.kind),
        reason: s.reason,
        entity_type: s.entity_type,
        entity_id,
        entity_label,
        customer_id: s.customer_id.map(|c| c.as_proto()),
        customer_name,
    }
}

/// Stored attachment JSON shape; `id` is absent on rows written before object ids were tracked.
#[derive(serde::Deserialize)]
struct StoredAttachment {
    filename: String,
    #[serde(default)]
    id: Option<String>,
}

pub fn parse_attachments(value: Option<&serde_json::Value>) -> Vec<ProtoSentEmailAttachment> {
    let Some(value) = value else {
        return vec![];
    };
    serde_json::from_value::<Vec<StoredAttachment>>(value.clone())
        .unwrap_or_default()
        .into_iter()
        .map(|a| ProtoSentEmailAttachment {
            id: a.id.unwrap_or_default(),
            filename: a.filename,
        })
        .collect()
}

// base64url(sent_at_micros_i64_be || uuid_bytes), exactly like the activity cursor.
pub fn encode_cursor(c: SentEmailCursor) -> String {
    let micros = c.sent_at.and_utc().timestamp_micros();
    let mut buf = [0u8; 8 + 16];
    buf[..8].copy_from_slice(&micros.to_be_bytes());
    buf[8..].copy_from_slice(c.id.as_uuid().as_bytes());
    URL_SAFE_NO_PAD.encode(buf)
}

pub fn decode_cursor(s: &str) -> Result<SentEmailCursor, Status> {
    let bytes = URL_SAFE_NO_PAD
        .decode(s)
        .map_err(|_| Status::invalid_argument("Invalid cursor"))?;
    if bytes.len() != 24 {
        return Err(Status::invalid_argument("Invalid cursor"));
    }
    let micros = i64::from_be_bytes(
        bytes[..8]
            .try_into()
            .map_err(|_| Status::invalid_argument("Invalid cursor"))?,
    );
    let sent_at = chrono::DateTime::from_timestamp_micros(micros)
        .ok_or_else(|| Status::invalid_argument("Invalid cursor"))?
        .naive_utc();
    let id =
        Uuid::from_slice(&bytes[8..]).map_err(|_| Status::invalid_argument("Invalid cursor"))?;
    Ok(SentEmailCursor {
        sent_at,
        id: EntityActivityId::from(id),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_round_trips() {
        let cursor = SentEmailCursor {
            sent_at: chrono::DateTime::from_timestamp_micros(1_700_000_000_123_456)
                .unwrap()
                .naive_utc(),
            id: EntityActivityId::new(),
        };
        let decoded = decode_cursor(&encode_cursor(cursor)).unwrap();
        assert_eq!(decoded.sent_at, cursor.sent_at);
        assert_eq!(decoded.id, cursor.id);
        assert!(decode_cursor("nope").is_err());
    }
}
