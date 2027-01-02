use crate::stats::{
    ActiveSubscriptionsCountRow, DailyNewSignups90DaysRow, NewSignupsTrend90DaysRow,
    PendingInvoicesByCurrencyRow, SubscriptionStateCountsRow, SubscriptionTrialConversionRateRow,
    SubscriptionTrialToPaidConversionRow,
};
use crate::{DbResult, PgConn};
use diesel::{ExpressionMethods, QueryDsl, sql_types};
use diesel_models_core::run::RunQueryDsl;

use crate::errors::IntoDbResult;
use common_domain::ids::TenantId;
use common_domain::timezone::Timezone;
use error_stack::ResultExt;

impl NewSignupsTrend90DaysRow {
    pub async fn get(conn: &mut PgConn, tenant_id: TenantId) -> DbResult<NewSignupsTrend90DaysRow> {
        let raw_sql = r"
        WITH signup_counts AS (SELECT DATE(created_at) AS signup_date, COUNT(*) AS daily_signups
                       FROM customer
                       WHERE tenant_id = $1
                         AND created_at >= $2::date - INTERVAL '180 days'
                       GROUP BY signup_date)
        SELECT COALESCE(SUM(daily_signups) FILTER (WHERE signup_date > $2::date - INTERVAL '90 days'),
                        0)::bigint  AS total_last_90_days,
               COALESCE(SUM(daily_signups) FILTER (WHERE signup_date <= $2::date - INTERVAL '90 days' AND
                        signup_date > $2::date - INTERVAL '180 days'), 0)::bigint  AS total_previous_90_days
        FROM signup_counts;
        ";

        diesel::sql_query(raw_sql)
            .bind::<sql_types::Uuid, _>(tenant_id)
            .bind::<sql_types::Date, _>(Timezone::UTC.day_of(common_clock::now()))
            .get_result::<NewSignupsTrend90DaysRow>(conn)
            .await
            .attach("Error while fetching revenue trend")
            .into_db_result()
    }
}

impl PendingInvoicesByCurrencyRow {
    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
    ) -> DbResult<Vec<PendingInvoicesByCurrencyRow>> {
        let raw_sql = r"
        SELECT
            i.currency AS currency,
            COUNT(*)::bigint AS count,
            COALESCE(SUM(i.total), 0)::bigint AS total
        FROM invoice i
        WHERE i.tenant_id = $1
          AND i.status = 'FINALIZED'
          AND i.paid_at IS NULL
        GROUP BY i.currency;
        ";

        diesel::sql_query(raw_sql)
            .bind::<sql_types::Uuid, _>(tenant_id)
            .get_results::<PendingInvoicesByCurrencyRow>(conn)
            .await
            .attach("Error while fetching pending invoices totals")
            .into_db_result()
    }
}

impl DailyNewSignups90DaysRow {
    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
    ) -> DbResult<Vec<DailyNewSignups90DaysRow>> {
        let raw_sql = r"
        WITH date_series AS (SELECT DATE(current_date - INTERVAL '1 day' * generate_series(0, 89)) AS date),
        daily_signups AS (SELECT DATE(created_at) AS signup_date,
                              COUNT(*)         AS daily_signups
                       FROM customer
                       WHERE tenant_id = $1
                         AND created_at >= $2::date - INTERVAL '90 days'
                       GROUP BY signup_date)
        SELECT ds.date                                                                        as signup_date,
               COALESCE(d.daily_signups, 0)                                                   AS daily_signups,
               COALESCE(SUM(COALESCE(d.daily_signups, 0)) OVER (ORDER BY ds.date), 0)::bigint AS total_signups_over_30_days
        FROM date_series ds
                 LEFT JOIN daily_signups d ON ds.date = d.signup_date
        ORDER BY ds.date;
        ";

        diesel::sql_query(raw_sql)
            .bind::<sql_types::Uuid, _>(tenant_id)
            .bind::<sql_types::Date, _>(Timezone::UTC.day_of(common_clock::now()))
            .get_results::<DailyNewSignups90DaysRow>(conn)
            .await
            .attach("Error while fetching daily new signups 90 days")
            .into_db_result()
    }
}

impl ActiveSubscriptionsCountRow {
    pub async fn get(
        conn: &mut PgConn,
        tenant_id: TenantId,
    ) -> DbResult<ActiveSubscriptionsCountRow> {
        use crate::enums::SubscriptionStatusEnum;
        use crate::schema::subscription::dsl as s_dsl;

        // Mirrors the subscriptions list "active" default (pending + trialing +
        // active) so this card matches its drill-down. The legacy end_date
        // column is never populated, so status is the source of truth.
        let active_statuses = vec![
            SubscriptionStatusEnum::PendingActivation,
            SubscriptionStatusEnum::TrialActive,
            SubscriptionStatusEnum::Active,
        ];

        let query = s_dsl::subscription
            .filter(s_dsl::tenant_id.eq(tenant_id))
            .filter(s_dsl::status.eq_any(active_statuses))
            .count();

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while get active subscriptions count")
            .into_db_result()
            .map(|c: i64| ActiveSubscriptionsCountRow { count: c as i32 })
    }
}

impl SubscriptionStateCountsRow {
    pub async fn get(
        conn: &mut PgConn,
        tenant_id: TenantId,
    ) -> DbResult<SubscriptionStateCountsRow> {
        let raw_sql = r"
        SELECT COUNT(*) FILTER (WHERE s.status = 'ACTIVE')                              AS paying,
               COUNT(*) FILTER (WHERE s.status IN ('TRIAL_ACTIVE', 'TRIAL_EXPIRED'))    AS trialing,
               COUNT(*) FILTER (WHERE s.status = 'PENDING_ACTIVATION')                  AS pending,
               COUNT(*) FILTER (WHERE s.status = 'TRIAL_ACTIVE'
                                  AND t.until_date BETWEEN $2::date AND $2::date + 7)   AS trials_ending_soon
        FROM subscription s
        LEFT JOIN subscription_trial t ON t.subscription_id = s.id
        WHERE s.tenant_id = $1
          AND s.status IN ('ACTIVE', 'TRIAL_ACTIVE', 'TRIAL_EXPIRED', 'PENDING_ACTIVATION');
        ";

        diesel::sql_query(raw_sql)
            .bind::<sql_types::Uuid, _>(tenant_id)
            .bind::<sql_types::Date, _>(Timezone::UTC.day_of(common_clock::now()))
            .get_result::<SubscriptionStateCountsRow>(conn)
            .await
            .attach("Error while counting subscriptions by state")
            .into_db_result()
    }
}

impl SubscriptionTrialConversionRateRow {
    /// Of the trials that ended in the last 90 days, the share converted to their paid plan.
    pub async fn get(
        conn: &mut PgConn,
        tenant_id: TenantId,
    ) -> DbResult<SubscriptionTrialConversionRateRow> {
        let raw_sql = r"
        SELECT COALESCE(ROUND(100.0 * COUNT(*) FILTER (WHERE t.outcome = 'CONVERTED')
                              / NULLIF(COUNT(*), 0), 2), 0) AS all_time_conversion_rate_percentage
        FROM subscription_trial t
        WHERE t.tenant_id = $1
          AND t.outcome IN ('CONVERTED', 'SWITCHED', 'CANCELLED')
          AND t.ended_at >= $2::date - INTERVAL '90 days';
        ";

        diesel::sql_query(raw_sql)
            .bind::<sql_types::Uuid, _>(tenant_id)
            .bind::<sql_types::Date, _>(Timezone::UTC.day_of(common_clock::now()))
            .get_result::<SubscriptionTrialConversionRateRow>(conn)
            .await
            .attach("Error while fetching subscription trial conversion rate")
            .into_db_result()
    }
}

impl SubscriptionTrialToPaidConversionRow {
    /// The last 12 months of trials, by the month they started: of those that ended, the share
    /// converted (in all, within 30 days, within 90 days).
    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
    ) -> DbResult<Vec<SubscriptionTrialToPaidConversionRow>> {
        let raw_sql = r"
        WITH months AS (
            SELECT generate_series(date_trunc('month', $2::date) - INTERVAL '11 months',
                                   date_trunc('month', $2::date), INTERVAL '1 month')::timestamp AS month
        ),
        ended AS (
            SELECT date_trunc('month', t.from_date)::timestamp AS month,
                   t.outcome = 'CONVERTED'                     AS converted,
                   t.ended_at::date - t.from_date              AS days
            FROM subscription_trial t
            WHERE t.tenant_id = $1
              AND t.outcome IN ('CONVERTED', 'SWITCHED', 'CANCELLED')
              AND t.from_date >= date_trunc('month', $2::date) - INTERVAL '11 months'
        ),
        monthly AS (
            SELECT m.month,
                   COUNT(e.month)                                         AS total_trials,
                   COUNT(*) FILTER (WHERE e.converted)                    AS conversions,
                   COUNT(*) FILTER (WHERE e.converted AND e.days <= 30)   AS conversions_30,
                   COUNT(*) FILTER (WHERE e.converted AND e.days <= 90)   AS conversions_90
            FROM months m
            LEFT JOIN ended e ON e.month = m.month
            GROUP BY m.month
        )
        SELECT month, total_trials, conversions,
               COALESCE(ROUND(100.0 * conversions / NULLIF(total_trials, 0), 2), 0)
                   AS conversion_rate_percentage,
               conversions_30,
               COALESCE(ROUND(100.0 * conversions_30 / NULLIF(total_trials, 0), 2), 0)
                   AS conversion_rate_30_percentage,
               conversions_90,
               COALESCE(ROUND(100.0 * conversions_90 / NULLIF(total_trials, 0), 2), 0)
                   AS conversion_rate_90_percentage
        FROM monthly
        ORDER BY month;
        ";

        diesel::sql_query(raw_sql)
            .bind::<sql_types::Uuid, _>(tenant_id)
            .bind::<sql_types::Date, _>(Timezone::UTC.day_of(common_clock::now()))
            .get_results::<SubscriptionTrialToPaidConversionRow>(conn)
            .await
            .attach("Error while fetching subscription trial to paid conversion")
            .into_db_result()
    }
}
