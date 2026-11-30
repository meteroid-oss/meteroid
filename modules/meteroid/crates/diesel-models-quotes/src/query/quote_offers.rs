use chrono::{DateTime, Utc};
use common_domain::ids::{OfferId, QuoteId, TenantId};
use diesel::upsert::excluded;
use diesel::{ExpressionMethods, OptionalExtension, QueryDsl, SelectableHelper};
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;

use crate::errors::IntoDbResult;
use crate::quote_offers::QuoteOfferRow;
use crate::{DbResult, PgConn};

impl QuoteOfferRow {
    /// Writes the quote's ask, unfrozen: a draft reads its offer as it is until published.
    pub async fn upsert(&self, conn: &mut PgConn) -> DbResult<()> {
        use crate::schema::quote_offer::dsl as q;

        let query = diesel::insert_into(q::quote_offer)
            .values(self)
            .on_conflict(q::quote_id)
            .do_update()
            .set((
                q::offer_id.eq(excluded(q::offer_id)),
                q::asked.eq(excluded(q::asked)),
                q::offer_snapshot.eq(None::<serde_json::Value>),
                q::frozen_at.eq(None::<DateTime<Utc>>),
            ));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while writing a quote's offer")
            .into_db_result()
            .map(|_| ())
    }

    pub async fn find(
        conn: &mut PgConn,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> DbResult<Option<QuoteOfferRow>> {
        use crate::schema::quote_offer::dsl as q;

        let query = q::quote_offer
            .filter(q::tenant_id.eq(tenant_id))
            .filter(q::quote_id.eq(quote_id))
            .select(QuoteOfferRow::as_select());

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .optional()
            .attach("Error while finding a quote's offer")
            .into_db_result()
    }

    pub async fn delete(conn: &mut PgConn, tenant_id: TenantId, quote_id: QuoteId) -> DbResult<()> {
        use crate::schema::quote_offer::dsl as q;

        let query = diesel::delete(q::quote_offer)
            .filter(q::tenant_id.eq(tenant_id))
            .filter(q::quote_id.eq(quote_id));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while deleting a quote's offer")
            .into_db_result()
            .map(|_| ())
    }

    /// The offer resolved at publish (`offer_id` NULL: the plan had none) and its snapshot.
    pub async fn freeze(
        conn: &mut PgConn,
        tenant_id: TenantId,
        quote_id: QuoteId,
        offer_id: Option<OfferId>,
        snapshot: serde_json::Value,
        at: DateTime<Utc>,
    ) -> DbResult<()> {
        use crate::schema::quote_offer::dsl as q;

        let query = diesel::update(q::quote_offer)
            .filter(q::tenant_id.eq(tenant_id))
            .filter(q::quote_id.eq(quote_id))
            .set((
                q::offer_id.eq(offer_id),
                q::offer_snapshot.eq(Some(snapshot)),
                q::frozen_at.eq(Some(at)),
            ));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while freezing a quote's offer")
            .into_db_result()
            .map(|_| ())
    }
}
