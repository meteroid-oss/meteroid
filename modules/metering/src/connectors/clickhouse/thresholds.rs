//! When each customer's running total of matching events first reached a threshold: the
//! moment a usage milestone is stamped at. Values are clamped at zero, so the total only grows.

use clickhouse::Client;
use error_stack::{Report, ResultExt};
use metric_core::sql::ast::{Expr, Frame, FrameBound, Ident, Item, Relation, Select, Window};
use metric_core::sql::{BindValue, EventDedup, EventsTable, VoidScope, render_scoped};
use tokio::io::AsyncBufReadExt;

use crate::connectors::errors::ConnectorError;
use crate::domain::{CustomerFirstEvent, UsageThresholdQuery};
use common_domain::ids::{BaseId, CustomerId, TenantId};

fn bind_str(value: &str) -> Expr {
    Expr::Bind(BindValue::String(value.to_string()))
}

fn property(name: &str) -> Expr {
    Expr::Index(Box::new(Expr::col("properties")), Box::new(bind_str(name)))
}

pub(super) fn threshold_query(
    events: &EventsTable,
    database: &str,
    tenant_id: uuid::Uuid,
    q: &UsageThresholdQuery,
) -> metric_core::sql::ast::Query {
    let customers: Vec<uuid::Uuid> = q.customer_ids.iter().map(|c| c.as_uuid()).collect();
    let mut filter = vec![
        Expr::col("tenant_id").eq(Expr::Uuid(tenant_id)),
        Expr::col("code").eq(bind_str(&q.event_code)),
        Expr::col("customer_id").in_set(Expr::Bind(BindValue::Uuids(customers.clone()))),
    ];
    for (name, values) in &q.filters {
        filter.push(property(name).in_set(Expr::Bind(BindValue::Strings(values.clone()))));
    }
    let source = events.source(database, tenant_id, EventDedup::Off).read(
        ["customer_id", "timestamp", "id", "properties"]
            .iter()
            .map(|c| Ident::trusted(c))
            .collect(),
        filter,
        VoidScope::default()
            .code(&q.event_code)
            .customers(customers),
    );
    let value = match &q.sum_property {
        None => Expr::Float(1.0),
        Some(name) => Expr::call(
            "greatest",
            [
                Expr::call("toFloat64OrZero", [property(name)]),
                Expr::Float(0.0),
            ],
        ),
    };
    let running = Select::new(
        vec![
            Item::as_(Expr::col("customer_id"), "customer_id"),
            Item::as_(Expr::col("timestamp"), "timestamp"),
            Item::as_(
                Expr::call("sum", [value]).over(Window {
                    partition_by: vec![Expr::col("customer_id")],
                    order_by: vec![Expr::col("timestamp"), Expr::col("id")],
                    frame: Some(Frame {
                        start: FrameBound::UnboundedPreceding,
                        end: FrameBound::CurrentRow,
                    }),
                }),
                "running",
            ),
        ],
        source,
    )
    .query();
    Select::new(
        vec![
            Item::as_(
                Expr::call("toString", [Expr::col("customer_id")]),
                "customer_id",
            ),
            Item::as_(
                Expr::call(
                    "toUnixTimestamp64Milli",
                    [Expr::call("min", [Expr::col("timestamp")])],
                ),
                "reached_at_ms",
            ),
        ],
        Relation::Subquery(Box::new(running), None),
    )
    .filter(vec![Expr::col("running").ge(Expr::Float(q.threshold))])
    .group_by(vec![Expr::col("customer_id")])
    .query()
}

#[derive(serde::Deserialize)]
struct ReachedRow {
    customer_id: String,
    reached_at_ms: i64,
}

pub(super) async fn list_customer_usage_thresholds(
    client: &Client,
    events: &EventsTable,
    database: &str,
    tenant_id: &TenantId,
    q: &UsageThresholdQuery,
) -> Result<Vec<CustomerFirstEvent>, Report<ConnectorError>> {
    // Chunked to stay under ClickHouse's max_query_size.
    const CUSTOMERS_PER_QUERY: usize = 1000;
    let mut out = Vec::new();
    for chunk in q.customer_ids.chunks(CUSTOMERS_PER_QUERY) {
        let scoped = UsageThresholdQuery {
            customer_ids: chunk.to_vec(),
            ..q.clone()
        };
        let read = threshold_query(events, database, tenant_id.as_uuid(), &scoped);
        let read = render_scoped(&read, &[], tenant_id.as_uuid())
            .map_err(|e| Report::new(ConnectorError::InvalidQuery(e)))?;
        let mut lines = read
            .into_query(client)
            .with_setting("max_execution_time", "30")
            .with_setting("output_format_json_quote_64bit_integers", "0")
            .fetch_bytes("JSONEachRow")
            .change_context(ConnectorError::QueryError)
            .attach("Failed to run the usage threshold query")?
            .lines();
        while let Some(line) = lines
            .next_line()
            .await
            .change_context(ConnectorError::QueryError)?
        {
            let row: ReachedRow =
                serde_json::from_str(&line).change_context(ConnectorError::QueryError)?;
            let Ok(id) = uuid::Uuid::parse_str(&row.customer_id) else {
                continue;
            };
            let Some(at) = chrono::DateTime::from_timestamp_millis(row.reached_at_ms) else {
                continue;
            };
            out.push(CustomerFirstEvent {
                customer_id: CustomerId::from(id),
                first_ingested_at: at,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_query_is_tenant_scoped_and_binds_every_value() {
        let tenant = uuid::Uuid::now_v7();
        let q = UsageThresholdQuery {
            event_code: "api_call".into(),
            filters: vec![("status".into(), vec!["200".into()])],
            sum_property: Some("tokens".into()),
            threshold: 100.0,
            customer_ids: vec![CustomerId::from(uuid::Uuid::now_v7())],
        };
        let events = EventsTable::new("raw_events_v2".to_string());
        let read = threshold_query(&events, "meteroid", tenant, &q);
        let rendered = render_scoped(&read, &[], tenant).expect("tenant scoped");
        // The voided-events exclusion of the source inlines the code itself, escaped.
        assert!(rendered.sql.contains("code = ?"), "{}", rendered.sql);
        assert!(!rendered.sql.contains("tokens"), "{}", rendered.sql);
        assert!(rendered.sql.contains("OVER"), "{}", rendered.sql);
    }
}
