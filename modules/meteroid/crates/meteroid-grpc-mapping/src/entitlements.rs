//! Entitlement values and effects between the store and the gRPC API.
use meteroid_app::conversions::ProtoConv;
use meteroid_grpc::meteroid::api::entitlements::v1 as proto;
use meteroid_store::domain::entitlement_fold::{Effect, GrantValue, LimitValue};
use meteroid_store::domain::entitlements::ConfigValue;
use rust_decimal::Decimal;
use tonic::Status;

fn invalid(what: &str) -> Status {
    Status::invalid_argument(format!("invalid {what}"))
}

fn decimal(s: Option<String>) -> Result<Option<Decimal>, Status> {
    s.as_ref().map(Decimal::from_proto_ref).transpose()
}

pub fn grant_value_to_proto(v: GrantValue) -> proto::EntitlementValue {
    use proto::entitlement_value::{BooleanValue, MeteredValue, Value};
    let config = |c: ConfigValue| Value::ConfigValue(config_value_to_proto(c));
    let value = match v {
        GrantValue::Boolean(enabled) => Value::BooleanValue(BooleanValue { enabled }),
        GrantValue::Limit(limit) => Value::MeteredValue(MeteredValue {
            limit: match limit {
                LimitValue::Amount(n) => Some(n.as_proto()),
                LimitValue::Off | LimitValue::Unlimited => None,
            },
            enabled: limit != LimitValue::Off,
        }),
        GrantValue::Number(n) => config(ConfigValue::Number(n)),
        GrantValue::Text(t) => config(ConfigValue::Text(t)),
        GrantValue::Json(j) => config(ConfigValue::Json(j)),
    };
    proto::EntitlementValue { value: Some(value) }
}

pub fn grant_value_from_proto(v: Option<proto::EntitlementValue>) -> Result<GrantValue, Status> {
    use proto::entitlement_value::Value;
    let value = v
        .and_then(|v| v.value)
        .ok_or_else(|| Status::invalid_argument("entitlement value is required"))?;
    Ok(match value {
        Value::BooleanValue(b) => GrantValue::Boolean(b.enabled),
        Value::MeteredValue(m) if !m.enabled => GrantValue::Limit(LimitValue::Off),
        Value::MeteredValue(m) => {
            GrantValue::Limit(decimal(m.limit)?.map_or(LimitValue::Unlimited, LimitValue::Amount))
        }
        Value::ConfigValue(c) => match config_value_from_proto(Some(c))? {
            ConfigValue::Boolean(b) => GrantValue::Boolean(b),
            ConfigValue::Number(n) => GrantValue::Number(n),
            ConfigValue::Text(t) => GrantValue::Text(t),
            ConfigValue::Json(j) => GrantValue::Json(j),
        },
    })
}

pub fn effect_to_proto(e: Effect) -> i32 {
    use proto::EntitlementEffect as E;
    (match e {
        Effect::Set => E::Set,
        Effect::Add => E::Add,
        Effect::RaiseTo => E::RaiseTo,
        Effect::CapAt => E::CapAt,
    }) as i32
}

/// `None`: the source's default effect.
pub fn effect_from_proto(v: i32) -> Result<Option<Effect>, Status> {
    use proto::EntitlementEffect as E;
    match E::try_from(v).map_err(|_| invalid("effect"))? {
        E::Unspecified => Ok(None),
        E::Set => Ok(Some(Effect::Set)),
        E::Add => Ok(Some(Effect::Add)),
        E::RaiseTo => Ok(Some(Effect::RaiseTo)),
        E::CapAt => Ok(Some(Effect::CapAt)),
    }
}

pub fn config_value_to_proto(v: ConfigValue) -> proto::ConfigValue {
    use proto::config_value::Value;
    proto::ConfigValue {
        value: Some(match v {
            ConfigValue::Number(d) => Value::Number(d.to_string()),
            ConfigValue::Boolean(b) => Value::Boolean(b),
            ConfigValue::Text(s) => Value::Text(s),
            ConfigValue::Json(j) => Value::Json(j.to_string()),
        }),
    }
}

pub fn config_value_from_proto(
    v: Option<proto::ConfigValue>,
) -> Result<ConfigValue, tonic::Status> {
    use proto::config_value::Value;
    match v.and_then(|c| c.value) {
        Some(Value::Number(s)) => {
            Ok(ConfigValue::Number(s.parse::<Decimal>().map_err(|_| {
                tonic::Status::invalid_argument("invalid config number value")
            })?))
        }
        Some(Value::Boolean(b)) => Ok(ConfigValue::Boolean(b)),
        Some(Value::Text(s)) => Ok(ConfigValue::Text(s)),
        Some(Value::Json(s)) => Ok(ConfigValue::Json(
            serde_json::from_str(&s)
                .map_err(|_| tonic::Status::invalid_argument("invalid config json value"))?,
        )),
        None => Err(tonic::Status::invalid_argument("config value is required")),
    }
}
