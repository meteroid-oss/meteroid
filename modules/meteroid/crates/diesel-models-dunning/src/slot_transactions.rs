use chrono::NaiveDateTime;

use crate::enums::SlotTransactionStatusEnum;
use common_domain::ids::{InvoiceId, ManagedQuantityId, SlotTransactionId, SubscriptionId};
use diesel::{Insertable, Queryable, Selectable};

#[derive(Queryable, Selectable, Debug, Insertable)]
#[diesel(table_name = crate::schema::slot_transaction)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct SlotTransactionRow {
    pub id: SlotTransactionId,
    pub subscription_id: SubscriptionId,
    pub delta: i32,
    pub prev_active_slots: i32,
    pub effective_at: NaiveDateTime,
    pub transaction_at: NaiveDateTime,
    pub unit: String,
    pub status: SlotTransactionStatusEnum,
    pub invoice_id: Option<InvoiceId>,
    pub managed_quantity_id: ManagedQuantityId,
    pub removal_waits_for_renewal: bool,
    #[diesel(skip_insertion)]
    pub store_committed_at: chrono::NaiveDateTime,
}
