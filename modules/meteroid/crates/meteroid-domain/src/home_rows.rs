//! Which rows of a Home section a member sees: each row reads one area's data, and is computed and
//! sent only to the members holding that area's read permission.

use std::collections::BTreeSet;

use common_domain::rbac::{Permission, RolePermissions};

pub trait HomeRow: Copy + Ord + 'static {
    const ALL: &'static [Self];

    fn permission(self) -> Permission;
}

/// The rows to compute; the others are withheld.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeRows<R: HomeRow>(BTreeSet<R>);

impl<R: HomeRow> HomeRows<R> {
    pub fn readable_with(permissions: &RolePermissions) -> Self {
        HomeRows(
            R::ALL
                .iter()
                .copied()
                .filter(|row| permissions.contains(row.permission()))
                .collect(),
        )
    }

    pub fn all() -> Self {
        HomeRows(R::ALL.iter().copied().collect())
    }

    pub fn contains(&self, row: R) -> bool {
        self.0.contains(&row)
    }

    pub fn any(&self, rows: &[R]) -> bool {
        rows.iter().any(|row| self.0.contains(row))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The rows left out, in [`HomeRow::ALL`]'s order.
    pub fn withheld(&self) -> Vec<R> {
        R::ALL
            .iter()
            .copied()
            .filter(|row| !self.0.contains(row))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::home_attention::AttentionRow;
    use crate::home_outlook::OutlookRow;

    #[test]
    fn an_admin_reads_every_row() {
        let attention = HomeRows::<AttentionRow>::readable_with(&RolePermissions::All);
        assert_eq!(attention, HomeRows::all());
        assert!(attention.withheld().is_empty());
        let outlook = HomeRows::<OutlookRow>::readable_with(&RolePermissions::All);
        assert!(outlook.withheld().is_empty());
    }

    #[test]
    fn no_permission_withholds_every_row() {
        let attention = HomeRows::<AttentionRow>::readable_with(&RolePermissions::none());
        assert!(attention.is_empty());
        assert_eq!(attention.withheld(), AttentionRow::ALL.to_vec());
        let outlook = HomeRows::<OutlookRow>::readable_with(&RolePermissions::none());
        assert_eq!(outlook.withheld(), OutlookRow::ALL.to_vec());
    }

    #[test]
    fn managing_invoices_reads_the_money_and_blocked_drafts() {
        let rows = HomeRows::<AttentionRow>::readable_with(&RolePermissions::Set(vec![
            Permission::InvoicesManage,
        ]));
        assert!(rows.any(&[AttentionRow::AtStake]));
        assert_eq!(
            rows.withheld(),
            vec![
                AttentionRow::RejectedEvents,
                AttentionRow::FailingWebhooks,
                AttentionRow::QuotesAwaitingSignature,
                AttentionRow::TrialsEnding,
                AttentionRow::Cancelling,
            ]
        );
    }

    #[test]
    fn each_attention_row_follows_its_own_area() {
        let only = |permission| {
            HomeRows::<AttentionRow>::readable_with(&RolePermissions::Set(vec![permission]))
        };
        let events = only(Permission::EventsRead);
        assert!(events.contains(AttentionRow::RejectedEvents));
        assert_eq!(events.withheld().len(), AttentionRow::ALL.len() - 1);

        let developers = only(Permission::DevelopersRead);
        assert!(developers.contains(AttentionRow::FailingWebhooks));
        assert_eq!(developers.withheld().len(), AttentionRow::ALL.len() - 1);

        let quotes = only(Permission::QuotesRead);
        assert!(quotes.contains(AttentionRow::QuotesAwaitingSignature));
        assert_eq!(quotes.withheld().len(), AttentionRow::ALL.len() - 1);

        let subscriptions = only(Permission::SubscriptionsRead);
        assert!(subscriptions.contains(AttentionRow::TrialsEnding));
        assert!(subscriptions.contains(AttentionRow::Cancelling));
        assert_eq!(subscriptions.withheld().len(), AttentionRow::ALL.len() - 2);
    }

    #[test]
    fn analytics_alone_reads_no_attention_or_outlook_row() {
        let analytics = RolePermissions::Set(vec![Permission::AnalyticsRead]);
        assert!(HomeRows::<AttentionRow>::readable_with(&analytics).is_empty());
        assert!(HomeRows::<OutlookRow>::readable_with(&analytics).is_empty());
    }

    #[test]
    fn commitments_follow_customers_and_the_rest_of_the_outlook_subscriptions() {
        let customers = HomeRows::<OutlookRow>::readable_with(&RolePermissions::Set(vec![
            Permission::CustomersRead,
        ]));
        assert!(customers.contains(OutlookRow::Commitments));
        assert_eq!(customers.withheld().len(), OutlookRow::ALL.len() - 1);

        let subscriptions = HomeRows::<OutlookRow>::readable_with(&RolePermissions::Set(vec![
            Permission::SubscriptionsManage,
        ]));
        assert_eq!(subscriptions.withheld(), vec![OutlookRow::Commitments]);
    }
}
