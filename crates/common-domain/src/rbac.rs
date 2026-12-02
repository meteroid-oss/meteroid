//! RBAC capability vocabulary.
//!
//! `Permission` is the compile-time source of truth for what a role can do.
//! The code owns the vocabulary: a permission that no route requires is inert,
//! and a route can only require a permission that exists here. Roles (built-in
//! or custom) are named *sets* of these permissions, resolved to
//! [`RolePermissions`] at request time.

use crate::auth::OrgMemberRole;
use serde::{Deserialize, Serialize};

/// A single capability. Grouped by product area, split read vs. manage where a
/// read-only role is meaningful. Transmitted as the stable [`Permission::code`]
/// string and stored as [`Permission::stored_code`] — never the discriminant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Permission {
    CustomersRead,
    CustomersManage,
    // Billing is split per sub-area so a role can e.g. manage subscriptions
    // without touching invoices. Codes keep the `billing:` prefix so they
    // group together in the UI.
    SubscriptionsRead,
    SubscriptionsManage,
    // Invoices and credit notes (credit notes are invoice corrections).
    InvoicesRead,
    InvoicesManage,
    // Resending invoice emails and running an invoice's payment reminders. Apart from manage so
    // support can chase a customer without editing invoices; implies reading them.
    InvoicesSend,
    // Manual payments, refunds, and adjustments of a customer's credit.
    PaymentsManage,
    QuotesRead,
    QuotesManage,
    // Finance configuration: invoicing entities, bank accounts, taxes, credit units, annexes.
    BillingSettingsRead,
    BillingSettingsManage,
    // Plans, prices, products, add-ons, coupons, schedules, metrics, entitlements.
    CatalogRead,
    CatalogManage,
    // Stats, segments, customer activity, saved views.
    AnalyticsRead,
    // Intelligence > SQL: read-only SQL over every billing table (customers,
    // invoices, payments, usage events), so it spans the per-area read
    // permissions and is granted on its own. Includes managing saved queries.
    SqlQuery,
    // Raw usage/metering events explorer (EventsService). Read-only in-app:
    // ingestion and CSV import go through the metering pipeline and batch jobs,
    // not this capability. Kept separate from developers so a role can inspect
    // usage events without seeing connectors, webhooks or API keys.
    EventsRead,
    // Signals and monitors (the `alerts:` codes predate the Signals name and are stored).
    AlertsRead,
    AlertsManage,
    // Targets and the plan: reading them, and setting them. Apart from alerts, so a role that
    // runs monitors does not rewrite the plan the board reads.
    TargetsRead,
    TargetsManage,
    // The books: chart of accounts, posting settings, journals, tax reports; closing months and
    // approving manual entries. Apart from settings, so a controller closes without integrations.
    AccountingRead,
    AccountingManage,
    // Operational policies: payment reminders and dunning, renewal notices, quote approval
    // rules, the activation definition and its milestones.
    PoliciesRead,
    PoliciesManage,
    // API keys, webhooks, connectors, data pipeline, workflows, batch jobs, event corrections.
    DevelopersRead,
    DevelopersManage,
    // The workspace itself: tenants, customer emails, notification channels, custom properties.
    SettingsRead,
    SettingsManage,
    // Invite/remove members, assign roles.
    MembersManage,
    // Create/edit/delete custom roles.
    RolesManage,
    // Org settings, MFA policy, SSO, the security and audit logs.
    OrganizationManage,
}

impl Permission {
    pub const ALL: [Permission; 32] = [
        Permission::CustomersRead,
        Permission::CustomersManage,
        Permission::SubscriptionsRead,
        Permission::SubscriptionsManage,
        Permission::InvoicesRead,
        Permission::InvoicesManage,
        Permission::InvoicesSend,
        Permission::PaymentsManage,
        Permission::QuotesRead,
        Permission::QuotesManage,
        Permission::BillingSettingsRead,
        Permission::BillingSettingsManage,
        Permission::CatalogRead,
        Permission::CatalogManage,
        Permission::AnalyticsRead,
        Permission::SqlQuery,
        Permission::EventsRead,
        Permission::AlertsRead,
        Permission::AlertsManage,
        Permission::TargetsRead,
        Permission::TargetsManage,
        Permission::AccountingRead,
        Permission::AccountingManage,
        Permission::PoliciesRead,
        Permission::PoliciesManage,
        Permission::DevelopersRead,
        Permission::DevelopersManage,
        Permission::SettingsRead,
        Permission::SettingsManage,
        Permission::MembersManage,
        Permission::RolesManage,
        Permission::OrganizationManage,
    ];

    /// Governance capabilities that a plain `Member` never holds. Everything
    /// else is granted to members to preserve pre-RBAC behaviour.
    pub const GOVERNANCE: [Permission; 3] = [
        Permission::MembersManage,
        Permission::RolesManage,
        Permission::OrganizationManage,
    ];

    /// Stable wire identifier, what the API lists and takes. Changing these is a
    /// breaking change to persisted custom roles.
    pub const fn code(self) -> &'static str {
        match self {
            Permission::CustomersRead => "customers:read",
            Permission::CustomersManage => "customers:manage",
            Permission::SubscriptionsRead => "billing:subscriptions:read",
            Permission::SubscriptionsManage => "billing:subscriptions:manage",
            Permission::InvoicesRead => "billing:invoices:read",
            Permission::InvoicesManage => "billing:invoices:manage",
            Permission::InvoicesSend => "billing:invoices:send",
            Permission::PaymentsManage => "billing:payments:manage",
            Permission::QuotesRead => "billing:quotes:read",
            Permission::QuotesManage => "billing:quotes:manage",
            Permission::BillingSettingsRead => "billing:settings:read",
            Permission::BillingSettingsManage => "billing:settings:manage",
            Permission::CatalogRead => "catalog:read",
            Permission::CatalogManage => "catalog:manage",
            Permission::AnalyticsRead => "analytics:read",
            Permission::SqlQuery => "analytics:sql",
            Permission::EventsRead => "events:read",
            Permission::AlertsRead => "alerts:read",
            Permission::AlertsManage => "alerts:manage",
            Permission::TargetsRead => "targets:read",
            Permission::TargetsManage => "targets:manage",
            Permission::AccountingRead => "accounting:read",
            Permission::AccountingManage => "accounting:manage",
            Permission::PoliciesRead => "policies:read",
            Permission::PoliciesManage => "policies:manage",
            Permission::DevelopersRead => "developers:read",
            Permission::DevelopersManage => "developers:manage",
            Permission::SettingsRead => "settings:read",
            Permission::SettingsManage => "settings:manage",
            Permission::MembersManage => "members:manage",
            Permission::RolesManage => "roles:manage",
            Permission::OrganizationManage => "organization:manage",
        }
    }

    /// The code a role row stores. The codes whose meaning narrowed in a split keep
    /// their old meaning in storage (see [`Permission::expand_stored_code`]), so the
    /// narrowed permission is stored under a code no older binary knows.
    pub const fn stored_code(self) -> &'static str {
        match self {
            Permission::SettingsRead => "settings:read:v2",
            Permission::SettingsManage => "settings:manage:v2",
            Permission::InvoicesManage => "billing:invoices:manage:v2",
            _ => self.code(),
        }
    }

    pub fn from_code(code: &str) -> Option<Permission> {
        Permission::ALL.into_iter().find(|p| p.code() == code)
    }

    /// Parse a *stored* code. Legacy codes keep the meaning they had when written:
    /// `billing:read|manage` expand to every billing sub-area, `settings:read|manage`
    /// to settings, developers, finance configuration and policies, and
    /// `billing:invoices:manage` also to payments and sending. Codes unknown to this
    /// binary are dropped. API input goes through the strict [`Permission::from_code`].
    pub fn expand_stored_code(code: &str) -> Vec<Permission> {
        use Permission::*;
        match code {
            "billing:read" => vec![SubscriptionsRead, InvoicesRead, QuotesRead],
            "billing:manage" => vec![
                SubscriptionsManage,
                InvoicesManage,
                InvoicesSend,
                PaymentsManage,
                QuotesManage,
            ],
            "billing:invoices:manage" => vec![InvoicesManage, InvoicesSend, PaymentsManage],
            "settings:read" => vec![
                SettingsRead,
                DevelopersRead,
                BillingSettingsRead,
                PoliciesRead,
            ],
            "settings:manage" => vec![
                SettingsManage,
                DevelopersManage,
                BillingSettingsManage,
                PoliciesManage,
            ],
            _ => Permission::ALL
                .into_iter()
                .find(|p| p.stored_code() == code)
                .into_iter()
                .collect(),
        }
    }

    /// Parse a role row's codes, legacy ones expanded, without duplicates.
    pub fn parse_stored<I, S>(codes: I) -> Vec<Permission>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut permissions = Vec::new();
        for permission in codes
            .into_iter()
            .flat_map(|c| Permission::expand_stored_code(c.as_ref()))
        {
            if !permissions.contains(&permission) {
                permissions.push(permission);
            }
        }
        permissions
    }

    /// The manage capability that subsumes this read capability, if any. Manage
    /// is a superset of view, so holding the returned permission implies `self`.
    /// `None` for permissions with no read/manage split (e.g. `AnalyticsRead`)
    /// or that are themselves a manage capability.
    pub const fn implied_by_manage(self) -> Option<Permission> {
        match self {
            Permission::CustomersRead => Some(Permission::CustomersManage),
            Permission::SubscriptionsRead => Some(Permission::SubscriptionsManage),
            Permission::InvoicesRead => Some(Permission::InvoicesManage),
            Permission::QuotesRead => Some(Permission::QuotesManage),
            Permission::BillingSettingsRead => Some(Permission::BillingSettingsManage),
            Permission::CatalogRead => Some(Permission::CatalogManage),
            Permission::AlertsRead => Some(Permission::AlertsManage),
            Permission::TargetsRead => Some(Permission::TargetsManage),
            Permission::AccountingRead => Some(Permission::AccountingManage),
            Permission::PoliciesRead => Some(Permission::PoliciesManage),
            Permission::DevelopersRead => Some(Permission::DevelopersManage),
            Permission::SettingsRead => Some(Permission::SettingsManage),
            _ => None,
        }
    }

    /// Whether holding `self` also grants `other`: its manage counterpart, and for
    /// invoice reads, sending invoices.
    pub fn is_implied_by(self, other: Permission) -> bool {
        self.implied_by_manage() == Some(other)
            || (self == Permission::InvoicesRead && other == Permission::InvoicesSend)
    }
}

// ALL must list every variant; bump this when adding a permission.
const _: () = assert!(Permission::ALL.len() == 32);

/// A resolved set of capabilities for an actor in an organization.
///
/// `All` is the admin wildcard: it holds every permission, including ones added
/// after the role was created. This is why admin is a variant rather than a
/// stored snapshot of [`Permission::ALL`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RolePermissions {
    All,
    Set(Vec<Permission>),
}

/// The permissions the auth middleware resolved for a member (or a support grant), carried in
/// the request extensions so handlers scope data by the same answer the route was allowed on.
#[derive(Debug, Clone)]
pub struct ResolvedPermissions(pub RolePermissions);

impl RolePermissions {
    pub fn contains(&self, permission: Permission) -> bool {
        match self {
            RolePermissions::All => true,
            RolePermissions::Set(set) => {
                set.contains(&permission) || set.iter().any(|held| permission.is_implied_by(*held))
            }
        }
    }

    /// The capabilities of a built-in `Member`: everything except governance.
    pub fn member_default() -> RolePermissions {
        RolePermissions::Set(
            Permission::ALL
                .into_iter()
                .filter(|p| !Permission::GOVERNANCE.contains(p))
                .collect(),
        )
    }

    pub fn none() -> RolePermissions {
        RolePermissions::Set(vec![])
    }

    /// Read-only capabilities: every `*Read` permission and nothing that mutates.
    /// Used for platform-admin support sessions, so `enforce` allows every getter
    /// and denies every manage/mutating route.
    pub fn read_only() -> RolePermissions {
        RolePermissions::Set(
            Permission::ALL
                .into_iter()
                .filter(|p| p.code().ends_with(":read"))
                .collect(),
        )
    }

    /// Resolve the built-in permissions for an [`OrgMemberRole`]. Custom roles
    /// bypass this and use their stored [`Permission`] set directly.
    pub fn for_builtin_role(role: OrgMemberRole) -> RolePermissions {
        match role {
            OrgMemberRole::Admin => RolePermissions::All,
            OrgMemberRole::Member => RolePermissions::member_default(),
        }
    }

    /// Parse a stored set of permission codes. Legacy codes expand via
    /// [`Permission::expand_stored_code`]; any other code no longer known to the
    /// current binary (removed/renamed) is silently dropped.
    pub fn from_codes<I, S>(codes: I) -> RolePermissions
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        RolePermissions::Set(Permission::parse_stored(codes))
    }

    pub fn to_codes(&self) -> Vec<String> {
        match self {
            RolePermissions::All => Permission::ALL
                .iter()
                .map(|p| p.code().to_string())
                .collect(),
            RolePermissions::Set(set) => set.iter().map(|p| p.code().to_string()).collect(),
        }
    }

    /// Codes for the client, expanded with what the held ones imply (mirrors
    /// [`RolePermissions::contains`]). Keeps the frontend's
    /// `has("billing:invoices:read")` true when only `billing:invoices:manage` or
    /// `billing:invoices:send` was stored, so one rule governs enforcement and UI gating.
    pub fn to_effective_codes(&self) -> Vec<String> {
        match self {
            RolePermissions::All => self.to_codes(),
            RolePermissions::Set(set) => {
                let mut perms = set.clone();
                for implied in Permission::ALL {
                    if !perms.contains(&implied) && self.contains(implied) {
                        perms.push(implied);
                    }
                }
                perms.iter().map(|p| p.code().to_string()).collect()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_unique_and_roundtrip() {
        for p in Permission::ALL {
            assert_eq!(Permission::from_code(p.code()), Some(p));
        }
        let unique: std::collections::HashSet<_> =
            Permission::ALL.iter().map(|p| p.code()).collect();
        assert_eq!(unique.len(), Permission::ALL.len());
    }

    #[test]
    fn admin_holds_everything_member_excludes_governance() {
        let admin = RolePermissions::for_builtin_role(OrgMemberRole::Admin);
        let member = RolePermissions::for_builtin_role(OrgMemberRole::Member);
        for p in Permission::ALL {
            assert!(admin.contains(p));
            assert_eq!(member.contains(p), !Permission::GOVERNANCE.contains(&p));
        }
    }

    #[test]
    fn manage_implies_read() {
        // A role granted only the manage capability can still perform reads.
        let set = RolePermissions::from_codes(["catalog:manage"]);
        assert!(set.contains(Permission::CatalogManage));
        assert!(set.contains(Permission::CatalogRead));
        // The implication does not leak across product areas.
        assert!(!set.contains(Permission::InvoicesRead));
        // Read without manage confers no manage capability.
        let read_only = RolePermissions::from_codes(["catalog:read"]);
        assert!(read_only.contains(Permission::CatalogRead));
        assert!(!read_only.contains(Permission::CatalogManage));
        // Every read with a manage counterpart is implied by that manage.
        for p in Permission::ALL {
            if let Some(manage) = p.implied_by_manage() {
                assert!(RolePermissions::Set(vec![manage]).contains(p));
            }
        }
    }

    #[test]
    fn effective_codes_expand_manage_to_read() {
        // A manage-only custom role reports its implied read to the client, so
        // `has("catalog:read")` matches server-side `contains`.
        let set = RolePermissions::from_codes(["catalog:manage"]);
        let codes = set.to_effective_codes();
        assert!(codes.contains(&"catalog:manage".to_string()));
        assert!(codes.contains(&"catalog:read".to_string()));
        assert!(!codes.contains(&"billing:invoices:read".to_string()));
        // Admin still lists the full permission set.
        assert_eq!(
            RolePermissions::All.to_effective_codes().len(),
            Permission::ALL.len()
        );
    }

    #[test]
    fn from_codes_drops_unknown() {
        let set = RolePermissions::from_codes(["customers:read", "bogus:code"]);
        assert!(set.contains(Permission::CustomersRead));
        assert_eq!(set, RolePermissions::Set(vec![Permission::CustomersRead]));
    }

    #[test]
    fn billing_areas_are_independent() {
        // The user-facing promise of the split: managing subscriptions grants
        // nothing on invoices or quotes, and vice versa.
        let subs = RolePermissions::from_codes(["billing:subscriptions:manage"]);
        assert!(subs.contains(Permission::SubscriptionsManage));
        assert!(subs.contains(Permission::SubscriptionsRead));
        assert!(!subs.contains(Permission::InvoicesRead));
        assert!(!subs.contains(Permission::QuotesRead));
        let invoices = RolePermissions::from_codes(["billing:invoices:manage"]);
        assert!(invoices.contains(Permission::InvoicesManage));
        assert!(!invoices.contains(Permission::SubscriptionsRead));
    }

    #[test]
    fn legacy_umbrella_codes_expand_to_all_billing_areas() {
        // Roles stored before the split keep their full billing access.
        let read = RolePermissions::from_codes(["billing:read"]);
        assert!(read.contains(Permission::SubscriptionsRead));
        assert!(read.contains(Permission::InvoicesRead));
        assert!(read.contains(Permission::QuotesRead));
        assert!(!read.contains(Permission::SubscriptionsManage));
        let manage = RolePermissions::from_codes(["billing:manage"]);
        for p in [
            Permission::SubscriptionsManage,
            Permission::InvoicesManage,
            Permission::QuotesManage,
            Permission::SubscriptionsRead,
        ] {
            assert!(manage.contains(p));
        }
        // Strict API-input parsing does not accept the legacy codes.
        assert_eq!(Permission::from_code("billing:manage"), None);
    }

    #[test]
    fn events_read_is_independent_read_only_capability() {
        // Reading usage events is its own capability, not implied by settings.
        let settings = RolePermissions::from_codes(["settings:manage"]);
        assert!(!settings.contains(Permission::EventsRead));
        let events = RolePermissions::from_codes(["events:read"]);
        assert!(events.contains(Permission::EventsRead));
        assert!(!events.contains(Permission::SettingsRead));
        // Read-only: no manage counterpart, yet held by Member and support sessions.
        assert_eq!(Permission::EventsRead.implied_by_manage(), None);
        assert!(RolePermissions::member_default().contains(Permission::EventsRead));
        assert!(RolePermissions::read_only().contains(Permission::EventsRead));
    }

    #[test]
    fn targets_are_apart_from_alerts() {
        // Running monitors does not grant rewriting the plan, nor reading it.
        let alerts = RolePermissions::from_codes(["alerts:manage"]);
        assert!(!alerts.contains(Permission::TargetsRead));
        assert!(!alerts.contains(Permission::TargetsManage));
        let reader = RolePermissions::from_codes(["targets:read"]);
        assert!(reader.contains(Permission::TargetsRead));
        assert!(!reader.contains(Permission::TargetsManage));
        assert!(RolePermissions::from_codes(["targets:manage"]).contains(Permission::TargetsRead));
    }

    #[test]
    fn legacy_settings_codes_keep_their_meaning() {
        // A role stored before the split holds every piece settings was split into.
        let manage = RolePermissions::from_codes(["settings:manage"]);
        for p in [
            Permission::SettingsManage,
            Permission::DevelopersManage,
            Permission::BillingSettingsManage,
            Permission::PoliciesManage,
            Permission::SettingsRead,
            Permission::DevelopersRead,
            Permission::BillingSettingsRead,
            Permission::PoliciesRead,
        ] {
            assert!(manage.contains(p), "{p:?}");
        }
        assert!(!manage.contains(Permission::AccountingRead));
        let read = RolePermissions::from_codes(["settings:read"]);
        for p in [
            Permission::SettingsRead,
            Permission::DevelopersRead,
            Permission::BillingSettingsRead,
            Permission::PoliciesRead,
        ] {
            assert!(read.contains(p), "{p:?}");
        }
        for p in [
            Permission::SettingsManage,
            Permission::DevelopersManage,
            Permission::BillingSettingsManage,
            Permission::PoliciesManage,
        ] {
            assert!(!read.contains(p), "{p:?}");
        }
    }

    #[test]
    fn legacy_invoices_manage_keeps_payments_and_sending() {
        let legacy = RolePermissions::from_codes(["billing:invoices:manage"]);
        for p in [
            Permission::InvoicesManage,
            Permission::PaymentsManage,
            Permission::InvoicesSend,
            Permission::InvoicesRead,
        ] {
            assert!(legacy.contains(p), "{p:?}");
        }
        let legacy_billing = RolePermissions::from_codes(["billing:manage"]);
        assert!(legacy_billing.contains(Permission::PaymentsManage));
        assert!(legacy_billing.contains(Permission::InvoicesSend));
    }

    #[test]
    fn a_role_written_now_reads_back_exactly() {
        // The narrowed permissions are stored apart from the legacy codes, so a role saved
        // with settings alone does not read back with developers, finance or policies.
        for p in Permission::ALL {
            assert_eq!(
                Permission::parse_stored([p.stored_code()]),
                vec![p],
                "{p:?}"
            );
        }
        let stored: std::collections::HashSet<_> =
            Permission::ALL.iter().map(|p| p.stored_code()).collect();
        assert_eq!(stored.len(), Permission::ALL.len());
        for legacy in [
            "billing:read",
            "billing:manage",
            "billing:invoices:manage",
            "settings:read",
            "settings:manage",
        ] {
            assert!(
                !stored.contains(legacy),
                "{legacy} is stored with its old meaning"
            );
        }
        let settings_only = RolePermissions::from_codes([Permission::SettingsManage.stored_code()]);
        assert!(settings_only.contains(Permission::SettingsRead));
        assert!(!settings_only.contains(Permission::DevelopersRead));
        assert!(!settings_only.contains(Permission::BillingSettingsRead));
        assert!(!settings_only.contains(Permission::PoliciesRead));
        let invoices_only = RolePermissions::from_codes([Permission::InvoicesManage.stored_code()]);
        assert!(!invoices_only.contains(Permission::PaymentsManage));
        assert!(!invoices_only.contains(Permission::InvoicesSend));
    }

    #[test]
    fn parsing_stored_codes_drops_duplicates() {
        let parsed = Permission::parse_stored(["settings:manage", "developers:manage"]);
        assert_eq!(
            parsed
                .iter()
                .filter(|p| **p == Permission::DevelopersManage)
                .count(),
            1
        );
    }

    #[test]
    fn sending_invoices_implies_reading_them_only() {
        let send = RolePermissions::Set(vec![Permission::InvoicesSend]);
        assert!(send.contains(Permission::InvoicesRead));
        assert!(!send.contains(Permission::InvoicesManage));
        assert!(!send.contains(Permission::PaymentsManage));
        let codes = send.to_effective_codes();
        assert!(codes.contains(&"billing:invoices:read".to_string()));
        assert!(!codes.contains(&"billing:invoices:manage".to_string()));
        // Paying and editing are apart from sending.
        let payments = RolePermissions::Set(vec![Permission::PaymentsManage]);
        assert!(!payments.contains(Permission::InvoicesManage));
        assert!(!payments.contains(Permission::InvoicesSend));
        let manage = RolePermissions::Set(vec![Permission::InvoicesManage]);
        assert!(!manage.contains(Permission::InvoicesSend));
        assert!(!manage.contains(Permission::PaymentsManage));
    }

    #[test]
    fn read_only_includes_the_split_reads() {
        let ro = RolePermissions::read_only();
        for p in [
            Permission::DevelopersRead,
            Permission::BillingSettingsRead,
            Permission::PoliciesRead,
            Permission::SettingsRead,
        ] {
            assert!(ro.contains(p), "{p:?}");
        }
        assert!(!ro.contains(Permission::InvoicesSend));
        assert!(!ro.contains(Permission::PaymentsManage));
    }

    #[test]
    fn read_only_grants_reads_and_denies_mutations() {
        let ro = RolePermissions::read_only();
        for p in Permission::ALL {
            // Security-critical: a support session must never hold a mutating capability.
            assert_eq!(ro.contains(p), p.code().ends_with(":read"), "{:?}", p);
        }
        assert!(ro.contains(Permission::CustomersRead));
        assert!(!ro.contains(Permission::CustomersManage));
        assert!(!ro.contains(Permission::OrganizationManage));
    }
}
