use crate::customer_acquisition::CustomerAcquisitionRow;
use crate::errors::IntoDbResult;
use crate::{DbResult, PgConn};
use common_domain::ids::{CustomerId, TenantId};
use diesel::sql_types::Bool;
use diesel::{ExpressionMethods, QueryDsl, SelectableHelper};
use diesel_async::RunQueryDsl;
use error_stack::ResultExt;

impl CustomerAcquisitionRow {
    pub async fn find_by_customers(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_ids: &[CustomerId],
    ) -> DbResult<Vec<CustomerAcquisitionRow>> {
        use crate::schema::customer_acquisition::dsl as a;

        let query = a::customer_acquisition
            .filter(a::tenant_id.eq(tenant_id))
            .filter(a::customer_id.eq_any(customer_ids))
            .select(CustomerAcquisitionRow::as_select());
        crate::debug_sql(&query);
        query
            .load(conn)
            .await
            .attach("Error while reading customer acquisition")
            .into_db_result()
    }

    /// The first touch is kept as a whole once recorded, unless `overwrite_touch`; motion and
    /// partner take the new value when one is given; `created_via` only goes in with the row.
    pub async fn upsert(
        &self,
        conn: &mut PgConn,
        overwrite_touch: bool,
    ) -> DbResult<CustomerAcquisitionRow> {
        diesel::sql_query(include_str!("../../sql/upsert_customer_acquisition.sql"))
            .bind::<diesel::sql_types::Uuid, _>(self.customer_id)
            .bind::<diesel::sql_types::Uuid, _>(self.tenant_id)
            .bind::<diesel::sql_types::Nullable<diesel::sql_types::Text>, _>(&self.source)
            .bind::<diesel::sql_types::Nullable<diesel::sql_types::Text>, _>(&self.medium)
            .bind::<diesel::sql_types::Nullable<diesel::sql_types::Text>, _>(&self.campaign)
            .bind::<diesel::sql_types::Nullable<diesel::sql_types::Text>, _>(&self.content)
            .bind::<diesel::sql_types::Nullable<diesel::sql_types::Text>, _>(&self.term)
            .bind::<diesel::sql_types::Nullable<diesel::sql_types::Text>, _>(&self.landing_page)
            .bind::<diesel::sql_types::Nullable<diesel::sql_types::Text>, _>(&self.referrer)
            .bind::<diesel::sql_types::Nullable<diesel::sql_types::Timestamp>, _>(self.touched_at)
            .bind::<diesel::sql_types::Nullable<diesel::sql_types::Text>, _>(&self.motion)
            .bind::<diesel::sql_types::Nullable<diesel::sql_types::Text>, _>(&self.partner)
            .bind::<diesel::sql_types::Text, _>(&self.captured_via)
            .bind::<diesel::sql_types::Timestamp, _>(self.updated_at)
            .bind::<Bool, _>(overwrite_touch)
            .bind::<diesel::sql_types::Nullable<diesel::sql_types::Text>, _>(&self.created_via)
            .get_result(conn)
            .await
            .attach("Error while recording customer acquisition")
            .into_db_result()
    }
}
