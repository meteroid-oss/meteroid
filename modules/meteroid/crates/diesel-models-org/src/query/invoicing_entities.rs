use crate::errors::IntoDbResult;
use crate::invoicing_entities::{
    InvoicingEntityProvidersRow, InvoicingEntityRow, InvoicingEntityRowPatch,
    InvoicingEntityRowProvidersPatch,
};

use crate::{DbResult, PgConn};

use crate::bank_accounts::BankAccountRow;
use crate::connectors::ConnectorRow;
use common_domain::ids::{ConnectorId, CustomerId, InvoiceId, InvoicingEntityId, TenantId};
use diesel::{
    BoolExpressionMethods, ExpressionMethods, JoinOnDsl, NullableExpressionMethods, QueryDsl,
    Selectable, SelectableHelper,
};
use error_stack::ResultExt;

impl InvoicingEntityRow {
    pub async fn list_by_ids(
        conn: &mut PgConn,
        ids: Vec<InvoicingEntityId>,
    ) -> DbResult<Vec<InvoicingEntityRow>> {
        use crate::schema::invoicing_entity::dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = dsl::invoicing_entity
            .filter(dsl::id.eq_any(ids))
            .select(InvoicingEntityRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while fetching invoicing entities by ids")
            .into_db_result()
    }

    pub async fn insert(&self, conn: &mut PgConn) -> DbResult<InvoicingEntityRow> {
        use crate::schema::invoicing_entity::dsl::invoicing_entity;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::insert_into(invoicing_entity)
            .values(self)
            .returning(InvoicingEntityRow::as_returning());

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while inserting organization")
            .into_db_result()
    }
    pub async fn list_by_tenant_id(
        conn: &mut PgConn,
        tenant_id: TenantId,
    ) -> DbResult<Vec<InvoicingEntityRow>> {
        use crate::schema::invoicing_entity::dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = dsl::invoicing_entity
            .filter(dsl::tenant_id.eq(tenant_id))
            .select(InvoicingEntityRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while fetching invoicing entities by tenant")
            .into_db_result()
    }

    pub async fn exists_any_for_tenant(conn: &mut PgConn, tenant_id: TenantId) -> DbResult<bool> {
        use crate::schema::invoicing_entity::dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::dsl::select(diesel::dsl::exists(
            dsl::invoicing_entity.filter(dsl::tenant_id.eq(tenant_id)),
        ));

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while checking if tenant has any invoicing entities")
            .into_db_result()
    }

    pub async fn is_in_use(
        conn: &mut PgConn,
        invoicing_entity_id: InvoicingEntityId,
        tenant_id: TenantId,
    ) -> DbResult<bool> {
        use crate::schema::customer::dsl as c_dsl;
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::dsl::select(diesel::dsl::exists(
            i_dsl::invoice
                .inner_join(c_dsl::customer.on(i_dsl::customer_id.eq(c_dsl::id)))
                .filter(i_dsl::tenant_id.eq(tenant_id))
                .filter(c_dsl::invoicing_entity_id.eq(invoicing_entity_id)),
        ));

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while checking if tenant has any invoicing entities")
            .into_db_result()
    }

    pub async fn get_default_invoicing_entity_for_tenant(
        conn: &mut PgConn,
        tenant_id: TenantId,
    ) -> DbResult<InvoicingEntityRow> {
        use crate::schema::invoicing_entity::dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = dsl::invoicing_entity
            .filter(dsl::tenant_id.eq(tenant_id))
            .filter(dsl::is_default.eq(true))
            .select(InvoicingEntityRow::as_select());

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while fetching default invoicing entity by tenant")
            .into_db_result()
    }

    /// The grace period and consolidation of the customer's invoicing entity: when its recurring
    /// invoices are issued after their period closes.
    pub async fn recurring_grace_of_customer(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
    ) -> DbResult<(i32, bool)> {
        use crate::schema::customer::dsl as c;
        use crate::schema::invoicing_entity::dsl;
        use diesel_models_core::run::RunQueryDsl;

        c::customer
            .inner_join(dsl::invoicing_entity.on(dsl::id.eq(c::invoicing_entity_id)))
            .filter(c::id.eq(customer_id))
            .filter(c::tenant_id.eq(tenant_id))
            .select((dsl::grace_period_hours, dsl::consolidate_recurring_invoices))
            .get_result(conn)
            .await
            .attach("Error while reading the invoicing grace of a customer")
            .into_db_result()
    }

    pub async fn require_billing_information_of_customer(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
    ) -> DbResult<bool> {
        use crate::schema::customer::dsl as c;
        use crate::schema::invoicing_entity::dsl;
        use diesel_models_core::run::RunQueryDsl;

        c::customer
            .inner_join(dsl::invoicing_entity.on(dsl::id.eq(c::invoicing_entity_id)))
            .filter(c::id.eq(customer_id))
            .filter(c::tenant_id.eq(tenant_id))
            .select(dsl::require_billing_information)
            .get_result(conn)
            .await
            .attach("Error while reading the billing information requirement of a customer")
            .into_db_result()
    }

    pub async fn get_invoicing_entity_by_id_and_tenant(
        conn: &mut PgConn,
        id: InvoicingEntityId,
        tenant_id: TenantId,
    ) -> DbResult<InvoicingEntityRow> {
        use crate::schema::invoicing_entity::dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = dsl::invoicing_entity
            .filter(dsl::id.eq(id))
            .filter(dsl::tenant_id.eq(tenant_id))
            .select(InvoicingEntityRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while fetching invoicing entity by id and tenant")
            .into_db_result()
    }

    pub async fn select_for_update_by_id_and_tenant(
        conn: &mut PgConn,
        id: InvoicingEntityId,
        tenant_id: TenantId,
    ) -> DbResult<InvoicingEntityRow> {
        use crate::schema::invoicing_entity::dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = dsl::invoicing_entity
            .for_no_key_update()
            .filter(dsl::id.eq(id))
            .filter(dsl::tenant_id.eq(tenant_id))
            .select(InvoicingEntityRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while fetching invoicing entity by id and tenant")
            .into_db_result()
    }

    pub async fn update_invoicing_entity_number(
        conn: &mut PgConn,
        id: InvoicingEntityId,
        tenant_id: TenantId,
        new_invoice_number: i64,
    ) -> DbResult<InvoicingEntityRow> {
        use crate::schema::invoicing_entity::dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(dsl::invoicing_entity)
            .filter(dsl::id.eq(id))
            .filter(dsl::tenant_id.eq(tenant_id))
            .set(dsl::next_invoice_number.eq(new_invoice_number + 1))
            .returning(InvoicingEntityRow::as_returning());

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while updating invoicing entity number")
            .into_db_result()
    }

    pub async fn update_credit_note_number(
        conn: &mut PgConn,
        id: InvoicingEntityId,
        tenant_id: TenantId,
        new_credit_note_number: i64,
    ) -> DbResult<InvoicingEntityRow> {
        use crate::schema::invoicing_entity::dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(dsl::invoicing_entity)
            .filter(dsl::id.eq(id))
            .filter(dsl::tenant_id.eq(tenant_id))
            .set(dsl::next_credit_note_number.eq(new_credit_note_number + 1))
            .returning(InvoicingEntityRow::as_returning());

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while updating credit note number")
            .into_db_result()
    }
}

impl InvoicingEntityRow {
    /// Entities routing card or direct debit to the connector.
    pub async fn list_routing_to_connector(
        conn: &mut PgConn,
        tenant_id: TenantId,
        connector_id: ConnectorId,
    ) -> DbResult<Vec<InvoicingEntityRow>> {
        use crate::schema::invoicing_entity::dsl;
        use diesel::BoolExpressionMethods;
        use diesel_models_core::run::RunQueryDsl;

        let query = dsl::invoicing_entity
            .filter(dsl::tenant_id.eq(tenant_id))
            .filter(
                dsl::card_provider_id
                    .eq(connector_id)
                    .or(dsl::direct_debit_provider_id.eq(connector_id)),
            )
            .order(dsl::legal_name.asc())
            .select(InvoicingEntityRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while listing invoicing entities routing to connector")
            .into_db_result()
    }

    /// Unroutes the connector from every rail (and the tax provider slot) of every entity.
    pub async fn clear_connector_routing(
        conn: &mut PgConn,
        tenant_id: TenantId,
        connector_id: ConnectorId,
    ) -> DbResult<()> {
        use crate::schema::invoicing_entity::dsl;
        use diesel_models_core::run::RunQueryDsl;

        diesel::update(dsl::invoicing_entity)
            .filter(dsl::tenant_id.eq(tenant_id))
            .filter(dsl::card_provider_id.eq(connector_id))
            .set(dsl::card_provider_id.eq(None::<ConnectorId>))
            .execute(conn)
            .await
            .attach("Error while clearing card routing")
            .into_db_result()?;

        diesel::update(dsl::invoicing_entity)
            .filter(dsl::tenant_id.eq(tenant_id))
            .filter(dsl::direct_debit_provider_id.eq(connector_id))
            .set(dsl::direct_debit_provider_id.eq(None::<ConnectorId>))
            .execute(conn)
            .await
            .attach("Error while clearing direct debit routing")
            .into_db_result()?;

        diesel::update(dsl::invoicing_entity)
            .filter(dsl::tenant_id.eq(tenant_id))
            .filter(dsl::tax_provider_id.eq(connector_id))
            .set(dsl::tax_provider_id.eq(None::<ConnectorId>))
            .execute(conn)
            .await
            .attach("Error while clearing tax provider")
            .into_db_result()?;

        Ok(())
    }
}

impl InvoicingEntityProvidersRow {
    pub async fn resolve_providers_by_id(
        conn: &mut PgConn,
        id: InvoicingEntityId,
        tenant_id: TenantId,
    ) -> DbResult<InvoicingEntityProvidersRow> {
        use crate::schema::bank_account::dsl as b_dsl;
        use crate::schema::connector::dsl as c_dsl;
        use crate::schema::invoicing_entity::dsl as i_dsl;

        use diesel::alias;
        use diesel_models_core::run::RunQueryDsl;

        let (card_connector, direct_debut_connector) = alias!(
            crate::schema::connector as card_connector,
            crate::schema::connector as direct_debut_connector
        );

        let query = i_dsl::invoicing_entity
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .filter(i_dsl::id.eq(id))
            .left_join(
                b_dsl::bank_account.on(i_dsl::bank_account_id
                    .eq(b_dsl::id.nullable())
                    .and(b_dsl::tenant_id.eq(i_dsl::tenant_id))),
            )
            .left_join(
                card_connector
                    .on(i_dsl::card_provider_id.eq(card_connector.field(c_dsl::id).nullable())),
            )
            .left_join(
                direct_debut_connector.on(i_dsl::direct_debit_provider_id
                    .eq(direct_debut_connector.field(c_dsl::id).nullable())),
            )
            .select((
                InvoicingEntityRow::as_select(),
                card_connector
                    .fields(<ConnectorRow as Selectable<diesel::pg::Pg>>::construct_selection())
                    .nullable(),
                direct_debut_connector
                    .fields(<ConnectorRow as Selectable<diesel::pg::Pg>>::construct_selection())
                    .nullable(),
                Option::<BankAccountRow>::as_select(),
            ));

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while resolving invoicing entity providers by tenant")
            .into_db_result()
    }

    pub async fn list_by_tenant_id(
        conn: &mut PgConn,
        tenant_id: &TenantId,
    ) -> DbResult<Vec<InvoicingEntityProvidersRow>> {
        use crate::schema::bank_account::dsl as b_dsl;
        use crate::schema::connector::dsl as c_dsl;
        use crate::schema::invoicing_entity::dsl as i_dsl;

        use diesel::alias;
        use diesel_models_core::run::RunQueryDsl;

        let (card_connector, direct_debut_connector) = alias!(
            crate::schema::connector as card_connector,
            crate::schema::connector as direct_debut_connector
        );

        let query = i_dsl::invoicing_entity
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .left_join(
                b_dsl::bank_account.on(i_dsl::bank_account_id
                    .eq(b_dsl::id.nullable())
                    .and(b_dsl::tenant_id.eq(i_dsl::tenant_id))),
            )
            .left_join(
                card_connector
                    .on(i_dsl::card_provider_id.eq(card_connector.field(c_dsl::id).nullable())),
            )
            .left_join(
                direct_debut_connector.on(i_dsl::direct_debit_provider_id
                    .eq(direct_debut_connector.field(c_dsl::id).nullable())),
            )
            .select((
                InvoicingEntityRow::as_select(),
                card_connector
                    .fields(<ConnectorRow as Selectable<diesel::pg::Pg>>::construct_selection())
                    .nullable(),
                direct_debut_connector
                    .fields(<ConnectorRow as Selectable<diesel::pg::Pg>>::construct_selection())
                    .nullable(),
                Option::<BankAccountRow>::as_select(),
            ));

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while fetching invoicing entities by tenant")
            .into_db_result()
    }
}

impl InvoicingEntityRowPatch {
    pub async fn patch_invoicing_entity(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
    ) -> DbResult<InvoicingEntityRow> {
        use crate::schema::invoicing_entity::dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(dsl::invoicing_entity)
            .filter(dsl::id.eq(self.id))
            .filter(dsl::tenant_id.eq(tenant_id))
            .set(self)
            .returning(InvoicingEntityRow::as_returning());

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while patching invoicing entity")
            .into_db_result()
    }
}

impl InvoicingEntityRowProvidersPatch {
    pub async fn patch_invoicing_entity_providers(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
    ) -> DbResult<InvoicingEntityRow> {
        use crate::schema::invoicing_entity::dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(dsl::invoicing_entity)
            .filter(dsl::id.eq(self.id))
            .filter(dsl::tenant_id.eq(tenant_id))
            .set(self)
            .returning(InvoicingEntityRow::as_returning());

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while patching invoicing entity")
            .into_db_result()
    }
}

pub async fn get_invoicing_entity_id_by_invoice_id(
    conn: &mut PgConn,
    tenant_id: TenantId,
    invoice_id: InvoiceId,
) -> DbResult<InvoicingEntityId> {
    use crate::schema::customer::dsl as c_dsl;
    use crate::schema::invoice::dsl as i_dsl;
    use diesel_models_core::run::RunQueryDsl;

    let query = i_dsl::invoice
        .inner_join(c_dsl::customer.on(i_dsl::customer_id.eq(c_dsl::id)))
        .filter(i_dsl::tenant_id.eq(tenant_id))
        .filter(i_dsl::id.eq(invoice_id))
        .select(c_dsl::invoicing_entity_id);

    let query = crate::debug_sql(query);

    query
        .get_result(conn)
        .await
        .attach("Error while retrieving invoicing entity id by invoice id")
        .into_db_result()
}
