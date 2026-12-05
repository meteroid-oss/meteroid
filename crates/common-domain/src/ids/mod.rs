use crate::id_type;
use sealed::sealed;
use std::error::Error;
use std::fmt::{Debug, Display};
use std::ops::Deref;
use uuid::Uuid;

mod alias_or;
mod macros;

pub use alias_or::AliasOr;

id_type!(OrganizationId, "org_");
id_type!(OrganizationInviteId, "org_inv_");
id_type!(TenantId, "ten_");
id_type!(UserId, "usr_");
id_type!(ApiTokenId, "tkn_");
id_type!(CustomerId, "cus_");
id_type!(SubscriptionId, "sub_");
id_type!(InvoiceId, "inv_");
id_type!(QuoteId, "quo_");
id_type!(QuoteSignatureId, "quo_sig_");
id_type!(QuotePriceComponentId, "quo_price_");
id_type!(QuoteAddOnId, "quo_add_");
id_type!(QuoteCouponId, "quo_cou_");
id_type!(QuoteTemplateId, "quo_tpl_");
id_type!(QuoteDraftId, "quo_drf_");
id_type!(QuoteRevisionId, "quo_rev_");
id_type!(QuoteEvidenceEventId, "quo_evd_");
id_type!(QuoteSignatureOtpId, "quo_otp_");
id_type!(QuoteApprovalRuleId, "quo_apr_");
id_type!(QuoteApprovalId, "quo_apv_");
id_type!(QuoteCommentId, "quo_cmt_");
id_type!(QuoteRecipientEngagementId, "quo_eng_");
id_type!(QuoteViewId, "quo_vw_");
id_type!(QuoteAttachmentId, "quo_att_");
id_type!(InvoicingEntityId, "ive_");
id_type!(InvoiceAnnexTemplateId, "iat_");
id_type!(AddOnId, "add_");
id_type!(AppliedCouponId, "sub_cou_");
id_type!(BankAccountId, "ba_");
id_type!(BillableMetricId, "bm_");
id_type!(CouponId, "cou_");
id_type!(CreditNoteId, "crn_");
id_type!(CustomerPaymentMethodId, "pm_");
id_type!(CustomerConnectionId, "ctn_");
id_type!(ConnectorId, "ctr_");
id_type!(ConnectorSyncIssueId, "csi_");
id_type!(EventId, "evt_");
id_type!(PaymentTransactionId, "pay_");
id_type!(ProductFamilyId, "pf_");
id_type!(ProductId, "prd_");
id_type!(PriceComponentId, "price_");
id_type!(SubscriptionPriceComponentId, "sub_price_");
id_type!(SubscriptionAddOnId, "sub_add_");
id_type!(PlanId, "plan_");
id_type!(PlanVersionId, "plv_");
// What a buyer picks when buying a plan version (Annual, Startup…).
id_type!(PlanOptionId, "opt_");
id_type!(StoredDocumentId, "doc_");
id_type!(SlotTransactionId, "slot_tx_");
id_type!(ManagedQuantityId, "mq_");
id_type!(RateCardId, "rc_");
id_type!(RateCardEntryId, "rce_");
// What a cost reports under in unit economics (Infrastructure, AI models…).
id_type!(CostCategoryId, "ccat_");
id_type!(CustomTaxId, "tax_");
id_type!(TaxCategoryId, "txc_");
id_type!(CheckoutSessionId, "che_");
id_type!(LicenseId, "lic_");
id_type!(LicenseSigningKeyId, "lsk_");
id_type!(PurchaseLinkId, "plk_");
id_type!(PurchaseLinkSessionId, "pls_");
id_type!(PlanVersionAddOnId, "pva_");
id_type!(PriceId, "pri_");
id_type!(ScheduledEventId, "sev_");
id_type!(SubscriptionPhaseId, "sph_");
// A subscription's dated add-on or discount (its timeline item).
id_type!(TimelineItemId, "tli_");
// An offer: a trial, grants or both, given at a subscription's creation or later (ADR 0019).
id_type!(OfferId, "ofr_");
id_type!(OfferGrantId, "ofg_");
id_type!(OfferApplicationId, "ofa_");
id_type!(VolumeAgreementId, "vag_");
id_type!(VolumeAgreementMemberId, "vagm_");
id_type!(ConnectedAccountId, "cacc_");
id_type!(OAuthAppId, "app_");
id_type!(BatchJobId, "bjob_");
id_type!(BatchJobChunkId, "bjch_");
id_type!(EntityActivityId, "act_");
id_type!(OrgSecurityAuditLogId, "secevt_");
id_type!(FeatureId, "feat_");
id_type!(EntitlementId, "ent_");
id_type!(ResourceTypeId, "rty_");
id_type!(ResourceId, "res_");
id_type!(AlertId, "alrt_");
id_type!(AlertEventId, "alev_");
id_type!(SavedViewId, "view_");
id_type!(MigrationSourceId, "migsrc_");
id_type!(MigrationCustomerId, "migcus_");
id_type!(MigrationSubscriptionId, "migsub_");
id_type!(MigrationPriceMappingId, "migmap_");
id_type!(MigrationSourceInvoiceId, "miginv_");
id_type!(MigrationUsageSnapshotId, "miguse_");
id_type!(MigrationShadowPeriodId, "migshp_");
id_type!(MigrationEventId, "migevt_");
id_type!(MigrationCampaignId, "migcmp_");
id_type!(MigrationCampaignMemberId, "migcmm_");
id_type!(MigrationCampaignSendId, "migcms_");
id_type!(EntityListViewId, "elv_");
id_type!(SqlQueryId, "sqlq_");
id_type!(SqlQueryRunId, "sqlr_");
id_type!(SqlQueryScheduleId, "sqls_");
id_type!(DataPipelineRunId, "dpr_");
id_type!(DashboardShareId, "dsh_");
id_type!(PortalTokenId, "ptok_");
id_type!(SegmentId, "seg_");
id_type!(PortalPolicyId, "ppol_");
id_type!(NotificationChannelId, "chan_");
id_type!(RoleId, "role_");
id_type!(SsoConnectionId, "sso_");
id_type!(OrganizationDomainId, "dom_");
id_type!(CustomPropertyDefinitionId, "cpd_");
id_type!(AccountViewId, "acv_");
id_type!(PaymentReminderSequenceId, "prs_");
id_type!(PaymentReminderStepId, "prst_");
id_type!(MetricTargetId, "mtgt_");
id_type!(MetricTargetChangeId, "mtch_");
// Customer credit: wallets (per-currency accounts), their grants and ledger entries.
id_type!(WalletId, "wal_");
id_type!(CreditGrantId, "cgr_");
id_type!(LedgerEntryId, "wle_");
// Usage paid from wallet credit ahead of its invoice.
id_type!(UsageSettlementId, "wus_");
// A top-up purchase of wallet credit, self-service or automatic.
id_type!(CreditOperationId, "cop_");
// Customer usage limits and customer-set budgets.
id_type!(UsageLimitId, "ulim_");
id_type!(SpendLimitId, "spl_");
id_type!(RetentionOfferId, "rofr_");
id_type!(RetentionReasonId, "rrsn_");
id_type!(RetentionSessionId, "rses_");
id_type!(PricingExperimentId, "pexp_");
id_type!(PricingExperimentCandidateId, "pexc_");
id_type!(PricingRolloutId, "prol_");
id_type!(RolloutId, "rlt_");
// A tenant-defined credit denomination that prices usage instead of money.
id_type!(CreditUnitId, "cun_");
// A credit unit's selling price in one currency.
id_type!(CreditUnitPriceId, "cup_");
// Revenue recognition: the general ledger accounts of an invoicing entity and what each posts to.
id_type!(LedgerAccountId, "gla_");
id_type!(LedgerAccountMappingId, "glm_");
id_type!(WebhookEndpointId, "whe_");
id_type!(WebhookMessageId, "whm_");
id_type!(WebhookDeliveryId, "whd_");
id_type!(WebhookAttemptId, "wha_");
id_type!(WorkflowId, "wfl_");
id_type!(WorkflowVersionId, "wfv_");
id_type!(WorkflowRunId, "wfr_");
id_type!(WorkflowStepRunId, "wfs_");
// A customer asking for features, a trial or more of a limit; one item per feature.
id_type!(FeatureRequestId, "freq_");
id_type!(FeatureRequestItemId, "freqi_");

#[derive(Debug)]
pub struct IdError(pub(crate) String);
impl Display for IdError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "IdError: {}", self.0)
    }
}

impl Error for IdError {}

#[sealed]
pub trait BaseId: Deref<Target = Uuid> {
    const PREFIX: &'static str;
    type IdType;

    fn new() -> Self::IdType;
    fn as_uuid(&self) -> Uuid {
        **self
    }
    fn parse_uuid(s: &str) -> Result<Self::IdType, IdError>;

    fn as_base62(&self) -> String {
        let original = self.as_uuid().as_u128();
        let rotated = original.rotate_left(67); // avoids similar-looking ids with the timestamp in first characters

        format!("{}{}", Self::PREFIX, base62::encode(rotated))
    }

    fn parse_base62(s: &str) -> Result<Self::IdType, IdError>;
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum EntitlementEntityId {
    Feature(FeatureId),
    /// A feature's defaults that reach every customer, its product held or not.
    FeatureEveryone(FeatureId),
    Customer(CustomerId),
    Plan(PlanId),
    PlanVersion(PlanVersionId),
    AddOn(AddOnId),
    Subscription(SubscriptionId),
    Quote(QuoteId),
}

impl EntitlementEntityId {
    /// Priority ladder used by the entitlement resolver. Higher value wins; ties merge.
    ///
    /// `Feature` is the tenant-wide baseline. `PlanVersion` outranks `AddOn` because the plan
    /// version is the authoritative composition of its linked add-ons — a plan version's own
    /// grant therefore overrides anything its add-ons contribute. `Subscription` and `Quote`
    /// share the next rank; they are never both present in the same resolution chain (a chain
    /// belongs to one customer's subscription *or* one quote, never both), so the tie never
    /// materialises at runtime. `Customer` sits at the **top**: a customer-level grant is an
    /// account-wide force that overrides everything a subscription composes or sets explicitly —
    /// the way to grant or deny a feature for a specific account regardless of (or in the absence
    /// of) a subscription. It wins everywhere for that customer, so set it sparingly.
    pub fn priority(&self) -> u8 {
        match self {
            Self::FeatureEveryone(_) | Self::Feature(_) => 0,
            Self::Plan(_) => 1,
            Self::AddOn(_) => 2,
            Self::PlanVersion(_) => 3,
            Self::Subscription(_) => 4,
            Self::Quote(_) => 4,
            Self::Customer(_) => 5,
        }
    }

    pub fn as_uuid(&self) -> Uuid {
        match self {
            Self::Feature(id) | Self::FeatureEveryone(id) => **id,
            Self::Customer(id) => **id,
            Self::Plan(id) => **id,
            Self::PlanVersion(id) => **id,
            Self::AddOn(id) => **id,
            Self::Subscription(id) => **id,
            Self::Quote(id) => **id,
        }
    }
}

/// `prefix_<base62>` as `(prefix_, uuid)`, whatever the id type: for rewriting ids inside
/// stored payloads, where the type of each id is not known.
pub fn split_base62(s: &str) -> Option<(&str, Uuid)> {
    let cut = s.rfind('_')? + 1;
    let (prefix, encoded) = s.split_at(cut);
    if prefix.len() < 2
        || encoded.is_empty()
        || !prefix[..cut - 1]
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b == b'_')
    {
        return None;
    }
    let decoded = base62::decode(encoded).ok()?;
    Some((prefix, Uuid::from_u128(decoded.rotate_right(67))))
}

/// The inverse of [`split_base62`].
pub fn join_base62(prefix: &str, id: Uuid) -> String {
    format!("{prefix}{}", base62::encode(id.as_u128().rotate_left(67)))
}

pub mod string_serde {
    use crate::ids::{BaseId, IdError};
    use serde::{Deserialize, Deserializer, Serializer};
    use std::str::FromStr;

    pub fn serialize<S, T>(id: &T, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
        T: BaseId + std::fmt::Display,
    {
        serializer.serialize_str(&id.to_string())
    }

    pub fn deserialize<'de, D, T>(deserializer: D) -> Result<T, D::Error>
    where
        D: Deserializer<'de>,
        T: BaseId + FromStr<Err = IdError> + std::fmt::Display,
    {
        let s = String::deserialize(deserializer)?;
        T::from_str(&s).map_err(serde::de::Error::custom)
    }
}

pub mod string_serde_opt {
    use crate::ids::{BaseId, string_serde};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S, T>(id: &Option<T>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
        T: BaseId + std::fmt::Display,
    {
        match id {
            Some(id) => string_serde::serialize(id, serializer),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
    where
        D: Deserializer<'de>,
        T: BaseId + Deserialize<'de>,
    {
        Option::deserialize(deserializer)
    }
}

pub mod string_serde_vec {
    use crate::ids::{BaseId, IdError};
    use serde::ser::SerializeSeq;
    use serde::{Deserialize, Deserializer, Serializer};
    use std::str::FromStr;

    pub fn serialize<S, T>(ids: &Vec<T>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
        T: BaseId + std::fmt::Display,
    {
        let mut seq = serializer.serialize_seq(Some(ids.len()))?;
        for element in ids {
            seq.serialize_element(element.to_string().as_str())?;
        }
        seq.end()
    }

    pub fn deserialize<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
    where
        D: Deserializer<'de>,
        T: BaseId + FromStr<Err = IdError> + std::fmt::Display,
    {
        let strs: Vec<String> = Vec::deserialize(deserializer)?;
        strs.into_iter()
            .map(|s| T::from_str(&s).map_err(serde::de::Error::custom))
            .collect()
    }
}

pub mod string_serde_vec_opt {
    use crate::ids::{BaseId, string_serde_vec};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S, T>(ids: &Option<Vec<T>>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
        T: BaseId + std::fmt::Display,
    {
        match ids {
            Some(ids) => string_serde_vec::serialize(ids, serializer),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D, T>(deserializer: D) -> Result<Option<Vec<T>>, D::Error>
    where
        D: Deserializer<'de>,
        T: BaseId + Deserialize<'de>,
    {
        Option::deserialize(deserializer)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn base62_round_trips_without_its_type() {
        let id = PlanVersionId::new();
        let encoded = id.as_base62();
        let (prefix, uuid) = split_base62(&encoded).unwrap();
        assert_eq!((prefix, uuid), (PlanVersionId::PREFIX, id.as_uuid()));
        assert_eq!(join_base62(prefix, uuid), encoded);
        assert_eq!(split_base62("no-prefix"), None);
    }

    use crate::ids::BaseId;
    use crate::ids::{
        CustomerId, PlanVersionId, join_base62, split_base62, string_serde, string_serde_opt,
        string_serde_vec, string_serde_vec_opt,
    };
    use serde::Deserialize;
    use serde::Serialize;
    use serde_json::json;
    use std::str::FromStr;

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct CustomerStrSerde {
        #[serde(with = "string_serde")]
        id: CustomerId,
        #[serde(with = "string_serde_opt")]
        opt_id: Option<CustomerId>,
        #[serde(with = "string_serde_vec")]
        vec_id: Vec<CustomerId>,
        #[serde(with = "string_serde_vec_opt")]
        opt_vec_id: Option<Vec<CustomerId>>,
    }

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct CustomerDefaultSerde {
        id: CustomerId,
    }

    #[test]
    fn test_to_from_string() {
        let id = CustomerId::new();
        let id_str = id.to_string();
        let parsed_id = CustomerId::from_str(&id_str).unwrap();
        assert_eq!(id, parsed_id)
    }

    #[test]
    fn an_id_reads_in_its_canonical_form_only() {
        let id = CustomerId::new();
        let suffix = id
            .as_base62()
            .strip_prefix(CustomerId::PREFIX)
            .unwrap()
            .to_owned();
        assert!(CustomerId::from_str(&format!("cus_0{suffix}")).is_err());
        assert!(CustomerId::from_str("cus_0NffrFeUfNV2Hi").is_err());
        assert!(CustomerId::from_str("cus_NffrFeUfNV2Hib").is_ok());
    }

    #[test]
    fn test_default() {
        let id = CustomerId::default();
        let id2 = CustomerId::default();

        assert_eq!(id, id2);
        assert_eq!(id.to_string().as_str(), "cus_7n42DGM5Tflk9n8mt7Fhc7")
    }

    #[test]
    fn test_parse_uuid() {
        let id = CustomerId::new();
        let id_str = id.0.to_string();
        let parsed_id = CustomerId::parse_uuid(&id_str).unwrap();
        assert_eq!(id, parsed_id)
    }

    #[test]
    fn test_default_uuid_serde() {
        let cus = CustomerDefaultSerde {
            id: CustomerId::default(),
        };
        let actual_ser = serde_json::to_value(&cus).unwrap();
        let expected_ser = json!({"id": "ffffffff-ffff-ffff-ffff-ffffffffffff"});

        assert_eq!(actual_ser, expected_ser);

        let deserialized: CustomerDefaultSerde = serde_json::from_value(expected_ser).unwrap();
        assert_eq!(deserialized, cus);
    }

    #[test]
    fn test_string_serde() {
        let cus = CustomerStrSerde {
            id: CustomerId::default(),
            opt_id: Some(CustomerId::default()),
            vec_id: vec![CustomerId::default()],
            opt_vec_id: Some(vec![CustomerId::default()]),
        };
        let actual_ser = serde_json::to_value(&cus).unwrap();

        let expected_ser = json!({"id": "cus_7n42DGM5Tflk9n8mt7Fhc7", "opt_id": "cus_7n42DGM5Tflk9n8mt7Fhc7",
                   "vec_id": ["cus_7n42DGM5Tflk9n8mt7Fhc7"], "opt_vec_id": ["cus_7n42DGM5Tflk9n8mt7Fhc7"]});

        assert_eq!(actual_ser, expected_ser);

        let deserialized: CustomerStrSerde = serde_json::from_value(expected_ser).unwrap();

        assert_eq!(deserialized, cus);
    }

    #[test]
    fn test_default_deserialize() {
        let str_ser = json!({"id": "cus_7n42DGM5Tflk9n8mt7Fhc7"});
        let default_ser = json!({"id": "ffffffff-ffff-ffff-ffff-ffffffffffff"});

        let str_deser: CustomerDefaultSerde = serde_json::from_value(str_ser).unwrap();
        let default_deser: CustomerDefaultSerde = serde_json::from_value(default_ser).unwrap();

        assert_eq!(str_deser, default_deser);
        assert_eq!(str_deser.id, CustomerId::default());
    }
}
