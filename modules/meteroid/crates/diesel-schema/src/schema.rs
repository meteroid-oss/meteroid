// @generated automatically by Diesel CLI.

pub mod sql_types {
    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "ActorTypeEnum"))]
    pub struct ActorTypeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "AdjustmentKindEnum"))]
    pub struct AdjustmentKindEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "AlertConditionKindEnum"))]
    pub struct AlertConditionKindEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "AlertEventStatusEnum"))]
    pub struct AlertEventStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "AlertSeverityEnum"))]
    pub struct AlertSeverityEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "ApiTokenKindEnum"))]
    pub struct ApiTokenKindEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "AppCountOpEnum"))]
    pub struct AppCountOpEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "BankAccountFormat"))]
    pub struct BankAccountFormat;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "BatchJobChunkStatusEnum"))]
    pub struct BatchJobChunkStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "BatchJobStatusEnum"))]
    pub struct BatchJobStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "BatchJobTypeEnum"))]
    pub struct BatchJobTypeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "BillingCycleAlignmentEnum"))]
    pub struct BillingCycleAlignmentEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "BillingMetricAggregateEnum"))]
    pub struct BillingMetricAggregateEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "BillingPeriodEnum"))]
    pub struct BillingPeriodEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "ChannelTypeEnum"))]
    pub struct ChannelTypeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "CheckoutSessionStatusEnum"))]
    pub struct CheckoutSessionStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "CheckoutTypeEnum"))]
    pub struct CheckoutTypeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "ConfigValueTypeEnum"))]
    pub struct ConfigValueTypeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "ConnectConnectionStatusEnum"))]
    pub struct ConnectConnectionStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "ConnectConnectionTypeEnum"))]
    pub struct ConnectConnectionTypeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "ConnectOnboardingModeEnum"))]
    pub struct ConnectOnboardingModeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "ConnectorProviderEnum"))]
    pub struct ConnectorProviderEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "ConnectorStatusEnum"))]
    pub struct ConnectorStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "ConnectorTypeEnum"))]
    pub struct ConnectorTypeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "ConnectorWebhookRouteEnum"))]
    pub struct ConnectorWebhookRouteEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "CreditExhaustedRuleEnum"))]
    pub struct CreditExhaustedRuleEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "CreditInputChangeKindEnum"))]
    pub struct CreditInputChangeKindEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "CreditNoteOriginEnum"))]
    pub struct CreditNoteOriginEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "CreditNoteStatus"))]
    pub struct CreditNoteStatus;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "CreditTypeEnum"))]
    pub struct CreditTypeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "CustomPropertyEntityTypeEnum"))]
    pub struct CustomPropertyEntityTypeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "CustomPropertyTypeEnum"))]
    pub struct CustomPropertyTypeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "CustomerTaxStatusEnum"))]
    pub struct CustomerTaxStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "CustomerTypeEnum"))]
    pub struct CustomerTypeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "CustomerVatValidationStatusEnum"))]
    pub struct CustomerVatValidationStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "DeadLetterStatusEnum"))]
    pub struct DeadLetterStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "DeclineKindEnum"))]
    pub struct DeclineKindEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "DunningExhaustedActionEnum"))]
    pub struct DunningExhaustedActionEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "EInvoicingFormatEnum"))]
    pub struct EInvoicingFormatEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "EInvoicingStatusEnum"))]
    pub struct EInvoicingStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "EmailDeliveryModeEnum"))]
    pub struct EmailDeliveryModeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "EmailKindAudienceModeEnum"))]
    pub struct EmailKindAudienceModeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "EmailSendClaimStateEnum"))]
    pub struct EmailSendClaimStateEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "EntitlementEffectEnum"))]
    pub struct EntitlementEffectEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "EntitlementEntityTypeEnum"))]
    pub struct EntitlementEntityTypeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "EntitlementLevelEnum"))]
    pub struct EntitlementLevelEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "EntitlementModeEnum"))]
    pub struct EntitlementModeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "EntityListTypeEnum"))]
    pub struct EntityListTypeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "FeatureKindEnum"))]
    pub struct FeatureKindEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "FeatureLimitCountedByEnum"))]
    pub struct FeatureLimitCountedByEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "FeatureRequestSourceEnum"))]
    pub struct FeatureRequestSourceEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "FeatureRequestStatusEnum"))]
    pub struct FeatureRequestStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "FeatureStatusEnum"))]
    pub struct FeatureStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "FeatureTypeEnum"))]
    pub struct FeatureTypeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "FeatureValueTypeEnum"))]
    pub struct FeatureValueTypeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "FeeTypeEnum"))]
    pub struct FeeTypeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "InvoiceAnnexKindEnum"))]
    pub struct InvoiceAnnexKindEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "InvoicePaymentStatus"))]
    pub struct InvoicePaymentStatus;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "InvoiceStatusEnum"))]
    pub struct InvoiceStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "InvoiceType"))]
    pub struct InvoiceType;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "JournalEntryKindEnum"))]
    pub struct JournalEntryKindEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "JournalEntryStatusEnum"))]
    pub struct JournalEntryStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "LedgerAccountRoleEnum"))]
    pub struct LedgerAccountRoleEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "MetricTargetChangeKindEnum"))]
    pub struct MetricTargetChangeKindEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "MetricTargetPeriodGrainEnum"))]
    pub struct MetricTargetPeriodGrainEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "MilestoneEnum"))]
    pub struct MilestoneEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "MRRMovementType"))]
    pub struct MrrMovementType;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "OrganizationUserRole"))]
    pub struct OrganizationUserRole;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "PaymentMethodTypeEnum"))]
    pub struct PaymentMethodTypeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "PaymentReminderStepActionEnum"))]
    pub struct PaymentReminderStepActionEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "PaymentStatusEnum"))]
    pub struct PaymentStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "PaymentTypeEnum"))]
    pub struct PaymentTypeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "PlanStatusEnum"))]
    pub struct PlanStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "PlanTypeEnum"))]
    pub struct PlanTypeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "PortalResourceKindEnum"))]
    pub struct PortalResourceKindEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "QuantityDecreaseEnum"))]
    pub struct QuantityDecreaseEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "QuantityIncreaseEnum"))]
    pub struct QuantityIncreaseEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "QuoteApprovalStatusEnum"))]
    pub struct QuoteApprovalStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "QuoteSignatureLevelEnum"))]
    pub struct QuoteSignatureLevelEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "QuoteSignerRoleEnum"))]
    pub struct QuoteSignerRoleEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "QuoteStatusEnum"))]
    pub struct QuoteStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "RateCardPurposeEnum"))]
    pub struct RateCardPurposeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "RateCardUnmatchedEnum"))]
    pub struct RateCardUnmatchedEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "RefundModeEnum"))]
    pub struct RefundModeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "ReminderEnrolledViaEnum"))]
    pub struct ReminderEnrolledViaEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "ReminderNotEnrolledReasonEnum"))]
    pub struct ReminderNotEnrolledReasonEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "ReminderStateEnum"))]
    pub struct ReminderStateEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "ReminderStopReasonEnum"))]
    pub struct ReminderStopReasonEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "RetentionOfferKindEnum"))]
    pub struct RetentionOfferKindEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "RetentionOutcomeEnum"))]
    pub struct RetentionOutcomeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "ReversalKindEnum"))]
    pub struct ReversalKindEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "RevrecPoolEnum"))]
    pub struct RevrecPoolEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "RevrecPostingScopeEnum"))]
    pub struct RevrecPostingScopeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "SandboxPoolStatusEnum"))]
    pub struct SandboxPoolStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "SandboxSeedStatusEnum"))]
    pub struct SandboxSeedStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "slot_transaction_status"))]
    pub struct SlotTransactionStatus;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "SpendLimitActionEnum"))]
    pub struct SpendLimitActionEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "SpendLimitSetByEnum"))]
    pub struct SpendLimitSetByEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "StoredObjectKindEnum"))]
    pub struct StoredObjectKindEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "SubscriptionActivationConditionEnum"))]
    pub struct SubscriptionActivationConditionEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "SubscriptionChangeKindEnum"))]
    pub struct SubscriptionChangeKindEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "SubscriptionEventType"))]
    pub struct SubscriptionEventType;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "SubscriptionFeeBillingPeriod"))]
    pub struct SubscriptionFeeBillingPeriod;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "SubscriptionStatusEnum"))]
    pub struct SubscriptionStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "TaxIdCollectionEnum"))]
    pub struct TaxIdCollectionEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "TaxResolverEnum"))]
    pub struct TaxResolverEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "TenantEnvironmentEnum"))]
    pub struct TenantEnvironmentEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "TenantStatusEnum"))]
    pub struct TenantStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "UnitConversionRoundingEnum"))]
    pub struct UnitConversionRoundingEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "UsageAtZeroEnum"))]
    pub struct UsageAtZeroEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "WebhookDeliveryStatusEnum"))]
    pub struct WebhookDeliveryStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "WebhookEndpointDisabledReasonEnum"))]
    pub struct WebhookEndpointDisabledReasonEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "WorkflowRunStatusEnum"))]
    pub struct WorkflowRunStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "WorkflowStepStatusEnum"))]
    pub struct WorkflowStepStatusEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "WorkflowTriggerTypeEnum"))]
    pub struct WorkflowTriggerTypeEnum;

    #[derive(diesel::query_builder::QueryId, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "xid8", schema = "pg_catalog"))]
    pub struct Xid8;
}

diesel::table! {
    activation_definition (tenant_id) {
        tenant_id -> Uuid,
        version -> Int4,
        steps -> Jsonb,
        activated_step -> Text,
        stall_after_days -> Int4,
        updated_by -> Nullable<Uuid>,
        updated_at -> Timestamp,
    }
}

diesel::table! {
    add_on (id) {
        id -> Uuid,
        name -> Text,
        tenant_id -> Uuid,
        created_at -> Timestamp,
        updated_at -> Timestamp,
        product_id -> Uuid,
        price_id -> Uuid,
        description -> Nullable<Text>,
        self_serviceable -> Bool,
        max_instances_per_subscription -> Nullable<Int4>,
        archived_at -> Nullable<Timestamp>,
        fee_structure -> Jsonb,
        code -> Text,
    }
}

diesel::table! {
    add_on_price (add_on_id, price_id) {
        add_on_id -> Uuid,
        price_id -> Uuid,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::AlertConditionKindEnum;
    use super::sql_types::AlertSeverityEnum;

    alert_definition (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        name -> Text,
        metric_key -> Text,
        condition_kind -> AlertConditionKindEnum,
        condition -> Jsonb,
        grain -> Text,
        filters -> Nullable<Jsonb>,
        cohort -> Nullable<Jsonb>,
        channels -> Jsonb,
        severity -> AlertSeverityEnum,
        cooldown_secs -> Int4,
        enabled -> Bool,
        created_at -> Timestamp,
        updated_at -> Nullable<Timestamp>,
        archived_at -> Nullable<Timestamp>,
        kind -> Text,
        last_evaluated_at -> Nullable<Timestamp>,
        last_active -> Nullable<Bool>,
        last_value -> Nullable<Float8>,
        last_impact_cents -> Nullable<Int8>,
        last_preview -> Nullable<Jsonb>,
        builtin_code -> Nullable<Text>,
        settings -> Nullable<Jsonb>,
        builtin_cursor -> Nullable<Uuid>,
        category -> Nullable<Text>,
        owner_user_id -> Nullable<Uuid>,
        muted_until -> Nullable<Timestamp>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::AlertSeverityEnum;
    use super::sql_types::AlertEventStatusEnum;

    alert_event (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        alert_definition_id -> Uuid,
        fired_at -> Timestamp,
        window_date -> Date,
        metric_value -> Float8,
        baseline_value -> Nullable<Float8>,
        score -> Nullable<Float8>,
        severity -> AlertSeverityEnum,
        status -> AlertEventStatusEnum,
        payload -> Jsonb,
        delivered_at -> Nullable<Timestamp>,
        acknowledged_at -> Nullable<Timestamp>,
        customer_id -> Nullable<Uuid>,
        driver_label -> Nullable<Text>,
        evidence -> Nullable<Jsonb>,
        impact_cents -> Nullable<Int8>,
        impact_currency -> Nullable<Text>,
    }
}

diesel::table! {
    alert_segment_member (alert_definition_id, customer_id) {
        alert_definition_id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        entered_at -> Timestamp,
        left_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    analytics_tombstone (table_name, id) {
        table_name -> Text,
        id -> Uuid,
        tenant_id -> Uuid,
        deleted_at -> Timestamptz,
    }
}

diesel::table! {
    analytics_dashboard_share (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        saved_view_id -> Uuid,
        token -> Nullable<Text>,
        snapshot -> Jsonb,
        created_at -> Timestamp,
        updated_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    analytics_projection_quarantine (stream, source_id) {
        stream -> Text,
        source_id -> Uuid,
        tenant_id -> Uuid,
        reason -> Text,
        first_seen_at -> Timestamptz,
        last_tried_at -> Timestamptz,
        resolved_at -> Nullable<Timestamptz>,
        resume_after -> Nullable<Uuid>,
    }
}

diesel::table! {
    analytics_saved_view (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        name -> Text,
        metric_key -> Text,
        visualization -> Text,
        config -> Jsonb,
        created_at -> Timestamp,
        updated_at -> Nullable<Timestamp>,
        archived_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    api_idempotency_key (tenant_id, operation, idempotency_key) {
        tenant_id -> Uuid,
        operation -> Text,
        idempotency_key -> Text,
        request_fingerprint -> Bytea,
        created_at -> Timestamptz,
        response_status -> Nullable<Int4>,
        response_body -> Nullable<Bytea>,
        response_content_type -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::ApiTokenKindEnum;

    api_token (id) {
        id -> Uuid,
        name -> Text,
        created_at -> Timestamp,
        tenant_id -> Uuid,
        hash -> Text,
        hint -> Text,
        first_used_at -> Nullable<Timestamp>,
        last_used_at -> Nullable<Timestamp>,
        kind -> ApiTokenKindEnum,
        allowed_origins -> Array<Nullable<Text>>,
        publishable_key -> Nullable<Text>,
        permissions -> Nullable<Jsonb>,
        expires_at -> Nullable<Timestamp>,
        lifetime_days -> Nullable<Int4>,
        replaced_by_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    applied_coupon (id) {
        id -> Uuid,
        coupon_id -> Uuid,
        customer_id -> Uuid,
        subscription_id -> Uuid,
        is_active -> Bool,
        applied_amount -> Nullable<Numeric>,
        applied_count -> Nullable<Int4>,
        last_applied_at -> Nullable<Timestamp>,
        created_at -> Timestamp,
        effective_from -> Date,
        fixed_amount -> Nullable<Numeric>,
        fixed_currency -> Nullable<Text>,
        add_on_ids -> Nullable<Array<Nullable<Uuid>>>,
        duration_months -> Nullable<Int4>,
        discounts_from -> Nullable<Date>,
        off_plan_windows -> Jsonb,
        off_plan_add_on_ids -> Nullable<Array<Nullable<Uuid>>>,
        store_committed_at -> Timestamptz,
        discounts_until -> Nullable<Date>,
        charge_kinds -> Nullable<Array<Nullable<Text>>>,
        charge_product_ids -> Nullable<Array<Nullable<Uuid>>>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::BankAccountFormat;

    bank_account (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        currency -> Text,
        country -> Text,
        bank_name -> Text,
        format -> BankAccountFormat,
        account_numbers -> Text,
        created_at -> Timestamp,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::BatchJobTypeEnum;
    use super::sql_types::BatchJobStatusEnum;

    batch_job (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        job_type -> BatchJobTypeEnum,
        status -> BatchJobStatusEnum,
        input_source_key -> Nullable<Text>,
        input_params -> Nullable<Jsonb>,
        total_items -> Nullable<Int4>,
        processed_items -> Int4,
        failed_items -> Int4,
        file_hash -> Nullable<Text>,
        locked_at -> Nullable<Timestamp>,
        created_by -> Uuid,
        created_at -> Timestamp,
        updated_at -> Timestamp,
        completed_at -> Nullable<Timestamp>,
        error_message -> Nullable<Text>,
        error_output_key -> Nullable<Text>,
        input_file_name -> Nullable<Text>,
        output_key -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::BatchJobChunkStatusEnum;

    batch_job_chunk (id) {
        id -> Uuid,
        job_id -> Uuid,
        tenant_id -> Uuid,
        chunk_index -> Int4,
        status -> BatchJobChunkStatusEnum,
        item_offset -> Int4,
        item_count -> Int4,
        processed_count -> Int4,
        failed_count -> Int4,
        retry_count -> Int4,
        max_retries -> Int4,
        locked_at -> Nullable<Timestamp>,
        retry_after -> Nullable<Timestamp>,
        events -> Jsonb,
        created_at -> Timestamp,
        updated_at -> Timestamp,
    }
}

diesel::table! {
    batch_job_entity (id) {
        id -> Uuid,
        batch_job_id -> Uuid,
        tenant_id -> Uuid,
        entity_type -> Text,
        entity_id -> Uuid,
        created_at -> Timestamp,
    }
}

diesel::table! {
    batch_job_item_failure (id) {
        id -> Uuid,
        chunk_id -> Uuid,
        job_id -> Uuid,
        tenant_id -> Uuid,
        item_index -> Int4,
        item_identifier -> Nullable<Text>,
        reason -> Text,
        created_at -> Timestamp,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::MrrMovementType;

    bi_mrr_movement_log (id) {
        id -> Uuid,
        description -> Text,
        movement_type -> MrrMovementType,
        net_mrr_change -> Int8,
        #[max_length = 3]
        currency -> Varchar,
        created_at -> Timestamp,
        applies_to -> Date,
        invoice_id -> Nullable<Uuid>,
        credit_note_id -> Nullable<Uuid>,
        plan_version_id -> Uuid,
        tenant_id -> Uuid,
        subscription_id -> Uuid,
        customer_id -> Uuid,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::BillingMetricAggregateEnum;
    use super::sql_types::UnitConversionRoundingEnum;

    billable_metric (id) {
        id -> Uuid,
        name -> Text,
        description -> Nullable<Text>,
        code -> Text,
        aggregation_type -> BillingMetricAggregateEnum,
        aggregation_key -> Nullable<Text>,
        unit_conversion_factor -> Nullable<Int4>,
        unit_conversion_rounding -> Nullable<UnitConversionRoundingEnum>,
        segmentation_matrix -> Nullable<Jsonb>,
        usage_group_key -> Nullable<Text>,
        created_at -> Timestamp,
        updated_at -> Nullable<Timestamp>,
        archived_at -> Nullable<Timestamp>,
        tenant_id -> Uuid,
        product_family_id -> Uuid,
        product_id -> Nullable<Uuid>,
        filters -> Nullable<Jsonb>,
        unit_singular -> Nullable<Text>,
        unit_plural -> Nullable<Text>,
        usage_breakdown_key -> Nullable<Text>,
        catalog_code -> Text,
        attributed_to_type_id -> Nullable<Uuid>,
        attribution_property -> Nullable<Text>,
        counts_money -> Bool,
        money_in_minor_units -> Bool,
    }
}

diesel::table! {
    billing_controller (tenant_id, customer_id) {
        tenant_id -> Uuid,
        customer_id -> Uuid,
        next_wake_at -> Nullable<Timestamptz>,
        dirty_since -> Nullable<Timestamptz>,
        lease_until -> Nullable<Timestamptz>,
        attempts -> Int4,
        last_error -> Nullable<Text>,
        first_failed_at -> Nullable<Timestamptz>,
        last_failed_at -> Nullable<Timestamptz>,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::BillingCycleAlignmentEnum;
    use super::sql_types::CheckoutSessionStatusEnum;
    use super::sql_types::CheckoutTypeEnum;

    checkout_session (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        plan_version_id -> Nullable<Uuid>,
        billing_start_date -> Nullable<Date>,
        billing_day_anchor -> Nullable<Int2>,
        net_terms -> Nullable<Int4>,
        trial_duration_days -> Nullable<Int4>,
        end_date -> Nullable<Date>,
        auto_advance_invoices -> Bool,
        charge_automatically -> Bool,
        invoice_memo -> Nullable<Text>,
        invoice_threshold -> Nullable<Numeric>,
        purchase_order -> Nullable<Text>,
        components -> Nullable<Jsonb>,
        add_ons -> Nullable<Jsonb>,
        coupon_code -> Nullable<Varchar>,
        coupon_ids -> Array<Nullable<Uuid>>,
        status -> CheckoutSessionStatusEnum,
        created_at -> Timestamptz,
        expires_at -> Nullable<Timestamptz>,
        completed_at -> Nullable<Timestamptz>,
        subscription_id -> Nullable<Uuid>,
        metadata -> Nullable<Jsonb>,
        checkout_type -> CheckoutTypeEnum,
        payment_methods_config -> Nullable<Jsonb>,
        change_date -> Nullable<Date>,
        success_url -> Nullable<Text>,
        cancel_url -> Nullable<Text>,
        coupon_code_before_payment -> Nullable<Varchar>,
        coupon_ids_before_payment -> Nullable<Array<Nullable<Uuid>>>,
        plan_option -> Nullable<Text>,
        resource_id -> Nullable<Uuid>,
        trial_free -> Nullable<Bool>,
        trial_offer_id -> Nullable<Uuid>,
        trial_request -> Nullable<Jsonb>,
        offer_request -> Nullable<Jsonb>,
        store_committed_at -> Timestamptz,
        billing_cycle -> Nullable<BillingCycleAlignmentEnum>,
    }
}

diesel::table! {
    connect_access_token (id) {
        id -> Uuid,
        token_hash -> Text,
        oauth_app_id -> Uuid,
        connected_organization_id -> Uuid,
        scopes -> Array<Nullable<Text>>,
        expires_at -> Timestamptz,
        created_at -> Timestamptz,
        revoked_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    connect_authorization_code (id) {
        id -> Uuid,
        code_hash -> Text,
        oauth_app_id -> Uuid,
        connected_organization_id -> Uuid,
        redirect_uri -> Text,
        scopes -> Array<Nullable<Text>>,
        code_challenge -> Nullable<Text>,
        code_challenge_method -> Nullable<Text>,
        expires_at -> Timestamptz,
        created_at -> Timestamptz,
        used_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::ConnectConnectionTypeEnum;
    use super::sql_types::ConnectConnectionStatusEnum;
    use super::sql_types::ConnectOnboardingModeEnum;

    connect_connected_account (id) {
        id -> Uuid,
        platform_organization_id -> Uuid,
        connected_organization_id -> Nullable<Uuid>,
        connection_type -> ConnectConnectionTypeEnum,
        status -> ConnectConnectionStatusEnum,
        onboarding_mode -> ConnectOnboardingModeEnum,
        onboarding_completed_at -> Nullable<Timestamptz>,
        metadata -> Nullable<Jsonb>,
        created_at -> Timestamptz,
        revoked_at -> Nullable<Timestamptz>,
        pending_email -> Nullable<Text>,
        pending_organization_name -> Nullable<Text>,
        pending_country -> Nullable<Text>,
        platform_customer_id -> Nullable<Uuid>,
        connected_tenant_id -> Nullable<Uuid>,
        granted_scopes -> Array<Nullable<Text>>,
    }
}

diesel::table! {
    connect_oauth_app (id) {
        id -> Uuid,
        organization_id -> Uuid,
        name -> Text,
        client_id -> Text,
        client_secret_hash -> Text,
        client_secret_hint -> Text,
        redirect_uris -> Array<Nullable<Text>>,
        scopes -> Array<Nullable<Text>>,
        is_active -> Bool,
        created_at -> Timestamptz,
        updated_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    connect_onboarding_link (id) {
        id -> Uuid,
        connected_account_id -> Uuid,
        token_hash -> Text,
        redirect_url -> Text,
        expires_at -> Timestamptz,
        used_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    connect_platform_settings (organization_id) {
        organization_id -> Uuid,
        is_platform_enabled -> Bool,
        default_scopes -> Array<Nullable<Text>>,
        branding_invoicing_entity_id -> Nullable<Uuid>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    connect_refresh_token (id) {
        id -> Uuid,
        token_hash -> Text,
        access_token_id -> Uuid,
        expires_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
        revoked_at -> Nullable<Timestamptz>,
        rotated_to_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::ConnectorTypeEnum;
    use super::sql_types::ConnectorProviderEnum;
    use super::sql_types::ConnectorStatusEnum;
    use super::sql_types::ConnectorWebhookRouteEnum;

    connector (id) {
        id -> Uuid,
        created_at -> Timestamp,
        tenant_id -> Uuid,
        alias -> Text,
        connector_type -> ConnectorTypeEnum,
        provider -> ConnectorProviderEnum,
        data -> Nullable<Jsonb>,
        sensitive -> Nullable<Text>,
        status -> ConnectorStatusEnum,
        updated_at -> Timestamp,
        account -> Nullable<Jsonb>,
        webhook_route -> Nullable<ConnectorWebhookRouteEnum>,
        credentials_error -> Nullable<Text>,
        credentials_error_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    connector_sync_issue (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        connector_id -> Uuid,
        resource_type -> Text,
        resource_id -> Uuid,
        message -> Text,
        occurrences -> Int4,
        first_seen_at -> Timestamptz,
        last_seen_at -> Timestamptz,
    }
}

diesel::table! {
    cost_card_settings (rate_card_id) {
        rate_card_id -> Uuid,
        tenant_id -> Uuid,
        cost_currency -> Text,
        reported_amount_property -> Nullable<Text>,
        reported_currency_property -> Nullable<Text>,
        reported_default_currency -> Nullable<Text>,
        reported_group_by -> Array<Nullable<Text>>,
        attributed_metric_id -> Nullable<Uuid>,
        updated_at -> Timestamptz,
        category_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    cost_category (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        name -> Text,
        kind -> Text,
        code -> Nullable<Text>,
        created_at -> Timestamptz,
        archived_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    cost_projection_cursor (rate_card_id) {
        rate_card_id -> Uuid,
        tenant_id -> Uuid,
        projected_through -> Nullable<Date>,
        dirty_from -> Nullable<Date>,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    cost_ratio (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        metric_id -> Nullable<Uuid>,
        ratio -> Numeric,
        effective_from -> Date,
        created_at -> Timestamptz,
        archived_at -> Nullable<Timestamptz>,
        category_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    coupon (id) {
        id -> Uuid,
        code -> Nullable<Text>,
        description -> Text,
        tenant_id -> Uuid,
        discount -> Nullable<Jsonb>,
        expires_at -> Nullable<Timestamp>,
        redemption_limit -> Nullable<Int4>,
        recurring_value -> Nullable<Int4>,
        reusable -> Bool,
        created_at -> Timestamp,
        updated_at -> Timestamp,
        redemption_count -> Int4,
        last_redemption_at -> Nullable<Timestamp>,
        disabled -> Bool,
        archived_at -> Nullable<Timestamp>,
        eligibility -> Nullable<Jsonb>,
        valid_from -> Nullable<Timestamp>,
        fixed_amounts -> Nullable<Jsonb>,
        duration_months -> Nullable<Int4>,
        offer_id -> Nullable<Uuid>,
        store_committed_at -> Timestamptz,
        charge_kinds -> Nullable<Array<Nullable<Text>>>,
        charge_product_ids -> Nullable<Array<Nullable<Uuid>>>,
    }
}

diesel::table! {
    coupon_add_on (coupon_id, add_on_id) {
        coupon_id -> Uuid,
        add_on_id -> Uuid,
    }
}

diesel::table! {
    coupon_plan (coupon_id, plan_id) {
        coupon_id -> Uuid,
        plan_id -> Uuid,
    }
}

diesel::table! {
    credit_balance_projection (account_id) {
        account_id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        computed_at -> Timestamptz,
        usage_as_of -> Timestamptz,
        pending_minor -> Int8,
        live_available_minor -> Int8,
        overage_minor -> Int8,
        per_grant -> Jsonb,
        metric_ids -> Array<Nullable<Uuid>>,
        per_subscription -> Jsonb,
        charged -> Nullable<Jsonb>,
        pending_by_product -> Jsonb,
        ledger_version -> Int8,
        unrated_usage -> Jsonb,
    }
}

diesel::table! {
    credit_customer_inputs (tenant_id, customer_id) {
        tenant_id -> Uuid,
        customer_id -> Uuid,
        inputs_token -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::Xid8;
    use super::sql_types::CreditInputChangeKindEnum;

    credit_input_change (shard, store_xid, id, created_on) {
        id -> Int8,
        store_xid -> Xid8,
        shard -> Int2,
        tenant_id -> Uuid,
        customer_id -> Nullable<Uuid>,
        kind -> CreditInputChangeKindEnum,
        created_on -> Date,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::Xid8;

    credit_input_change_retention (partition_day) {
        partition_day -> Date,
        max_store_xid -> Nullable<Xid8>,
        max_id -> Nullable<Int8>,
        dropped_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::CreditNoteStatus;
    use super::sql_types::CreditTypeEnum;
    use super::sql_types::EInvoicingStatusEnum;
    use super::sql_types::Xid8;
    use super::sql_types::CreditNoteOriginEnum;

    credit_note (id) {
        id -> Uuid,
        credit_note_number -> Text,
        status -> CreditNoteStatus,
        created_at -> Timestamptz,
        updated_at -> Nullable<Timestamptz>,
        finalized_at -> Nullable<Timestamptz>,
        voided_at -> Nullable<Timestamptz>,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        invoice_id -> Uuid,
        invoice_number -> Text,
        plan_version_id -> Nullable<Uuid>,
        subscription_id -> Nullable<Uuid>,
        currency -> Text,
        subtotal -> Int8,
        tax_amount -> Int8,
        total -> Int8,
        refunded_amount_cents -> Int8,
        credited_amount_cents -> Int8,
        line_items -> Jsonb,
        tax_breakdown -> Jsonb,
        reason -> Nullable<Text>,
        memo -> Nullable<Text>,
        customer_details -> Jsonb,
        seller_details -> Jsonb,
        pdf_document_id -> Nullable<Uuid>,
        conn_meta -> Nullable<Jsonb>,
        invoicing_entity_id -> Uuid,
        credit_type -> CreditTypeEnum,
        store_committed_at -> Timestamptz,
        custom_properties -> Jsonb,
        einvoicing_status -> Nullable<EInvoicingStatusEnum>,
        einvoicing_report -> Nullable<Jsonb>,
        xml_document_id -> Nullable<Uuid>,
        debt_cancelled_amount_cents -> Int8,
        credited_retired_balance -> Bool,
        voids_invoice -> Bool,
        store_xid -> Nullable<Xid8>,
        origin -> CreditNoteOriginEnum,
        issue_date -> Nullable<Date>,
    }
}

diesel::table! {
    credit_recompute_mark (tenant_id, customer_id) {
        tenant_id -> Uuid,
        customer_id -> Uuid,
        marked_at -> Timestamptz,
    }
}

diesel::table! {
    credit_tenant_inputs (tenant_id) {
        tenant_id -> Uuid,
        inputs_token -> Int8,
    }
}

diesel::table! {
    credit_unit (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        code -> Text,
        name -> Text,
        plural_name -> Text,
        symbol -> Nullable<Text>,
        precision -> Int2,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        archived_at -> Nullable<Timestamptz>,
        product_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    credit_unit_price (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        credit_unit_id -> Uuid,
        currency -> Text,
        unit_price -> Numeric,
        created_at -> Timestamptz,
        archived_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    credit_usage_settlement (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        account_id -> Uuid,
        subscription_id -> Uuid,
        period_start -> Date,
        event_time_bound -> Timestamptz,
        amount -> Int8,
        tax_inclusive_rate -> Nullable<Numeric>,
        give_back_source_id -> Uuid,
        invoice_id -> Nullable<Uuid>,
        created_at -> Timestamptz,
        returned_at -> Nullable<Timestamptz>,
        tax_minor -> Int8,
        ordinal -> Int4,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::CustomPropertyEntityTypeEnum;
    use super::sql_types::CustomPropertyTypeEnum;

    custom_property_definition (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        entity_type -> CustomPropertyEntityTypeEnum,
        key -> Text,
        name -> Text,
        description -> Nullable<Text>,
        property_type -> CustomPropertyTypeEnum,
        config -> Jsonb,
        required -> Bool,
        default_value -> Nullable<Jsonb>,
        display_order -> Int4,
        archived_at -> Nullable<Timestamp>,
        created_at -> Timestamp,
        updated_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    custom_tax (id) {
        id -> Uuid,
        invoicing_entity_id -> Uuid,
        name -> Text,
        tax_code -> Text,
        rules -> Jsonb,
        tax_category_id -> Nullable<Uuid>,
        tenant_id -> Uuid,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::CustomerVatValidationStatusEnum;
    use super::sql_types::CustomerTypeEnum;
    use super::sql_types::CustomerTaxStatusEnum;

    customer (id) {
        id -> Uuid,
        name -> Text,
        created_at -> Timestamp,
        updated_at -> Nullable<Timestamp>,
        archived_at -> Nullable<Timestamp>,
        tenant_id -> Uuid,
        alias -> Nullable<Text>,
        billing_email -> Nullable<Text>,
        phone -> Nullable<Text>,
        balance_value_cents -> Int8,
        currency -> Nullable<Text>,
        billing_address -> Nullable<Jsonb>,
        shipping_address -> Nullable<Jsonb>,
        invoicing_entity_id -> Uuid,
        current_payment_method_id -> Nullable<Uuid>,
        vat_number -> Nullable<Text>,
        invoicing_emails -> Array<Nullable<Text>>,
        conn_meta -> Nullable<Jsonb>,
        vat_number_format_valid -> Bool,
        custom_taxes -> Jsonb,
        connected_account_id -> Nullable<Uuid>,
        vat_number_validation_status -> Nullable<CustomerVatValidationStatusEnum>,
        vat_number_checked_at -> Nullable<Timestamp>,
        vat_number_vies_check -> Nullable<Jsonb>,
        store_committed_at -> Timestamptz,
        custom_properties -> Jsonb,
        customer_type -> CustomerTypeEnum,
        first_name -> Nullable<Text>,
        last_name -> Nullable<Text>,
        tax_status -> CustomerTaxStatusEnum,
        exemption_reason -> Nullable<Text>,
        legal_number -> Nullable<Text>,
        preferred_locales -> Array<Nullable<Text>>,
        owner_user_id -> Nullable<Uuid>,
        payment_reminders_opt_out -> Bool,
        payment_reminder_sequence_id -> Nullable<Uuid>,
        buyer_reference -> Nullable<Text>,
        parent_customer_id -> Nullable<Uuid>,
        electronic_address_scheme -> Nullable<Text>,
        electronic_address -> Nullable<Text>,
        timezone -> Text,
        timezone_history -> Nullable<Jsonb>,
    }
}

diesel::table! {
    customer_acquisition (customer_id) {
        customer_id -> Uuid,
        tenant_id -> Uuid,
        source -> Nullable<Text>,
        medium -> Nullable<Text>,
        campaign -> Nullable<Text>,
        content -> Nullable<Text>,
        term -> Nullable<Text>,
        landing_page -> Nullable<Text>,
        referrer -> Nullable<Text>,
        touched_at -> Nullable<Timestamp>,
        motion -> Nullable<Text>,
        partner -> Nullable<Text>,
        captured_via -> Text,
        created_at -> Timestamp,
        updated_at -> Timestamp,
        store_committed_at -> Timestamptz,
        created_via -> Nullable<Text>,
    }
}

diesel::table! {
    customer_activation_refresh (tenant_id) {
        tenant_id -> Uuid,
        refreshed_at -> Timestamp,
    }
}

diesel::table! {
    customer_activation_state (customer_id) {
        customer_id -> Uuid,
        tenant_id -> Uuid,
        definition_version -> Int4,
        anchored_at -> Timestamp,
        status -> Text,
        stage -> Nullable<Text>,
        next_step -> Nullable<Text>,
        subscribed_at -> Nullable<Timestamp>,
        first_invoiced_at -> Nullable<Timestamp>,
        first_paid_at -> Nullable<Timestamp>,
        activated_at -> Nullable<Timestamp>,
        last_progress_at -> Timestamp,
        stall_reason -> Nullable<Text>,
        stalled_since -> Nullable<Timestamp>,
        mrr_cents -> Int8,
        unpaid_cents -> Int8,
        currency -> Text,
        plan_id -> Nullable<Uuid>,
        milestones -> Jsonb,
        updated_at -> Timestamp,
        store_committed_at -> Timestamptz,
    }
}

diesel::table! {
    customer_balance_pending_tx (id) {
        id -> Uuid,
        created_at -> Timestamp,
        updated_at -> Timestamp,
        amount_cents -> Int8,
        note -> Nullable<Text>,
        invoice_id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        tx_id -> Nullable<Uuid>,
        created_by -> Uuid,
    }
}

diesel::table! {
    customer_balance_tx (id) {
        id -> Uuid,
        created_at -> Timestamp,
        amount_cents -> Int8,
        balance_cents_after -> Int8,
        note -> Nullable<Text>,
        invoice_id -> Nullable<Uuid>,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        created_by -> Nullable<Uuid>,
        currency -> Text,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::PaymentMethodTypeEnum;

    customer_connection (id) {
        id -> Uuid,
        customer_id -> Uuid,
        connector_id -> Uuid,
        supported_payment_types -> Nullable<Array<Nullable<PaymentMethodTypeEnum>>>,
        external_customer_id -> Text,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::UsageAtZeroEnum;

    customer_credit_account (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        currency -> Text,
        created_at -> Timestamptz,
        low_balance_thresholds_minor -> Array<Nullable<Int8>>,
        credit_unit_id -> Nullable<Uuid>,
        unit_price -> Nullable<Numeric>,
        unit_price_currency -> Nullable<Text>,
        ledger_version -> Int8,
        usage_at_zero -> UsageAtZeroEnum,
    }
}

diesel::table! {
    customer_credit_auto_top_up (account_id) {
        account_id -> Uuid,
        tenant_id -> Uuid,
        method -> Text,
        threshold_minor -> Int8,
        amount_minor -> Nullable<Int8>,
        target_minor -> Nullable<Int8>,
        minimum_minor -> Nullable<Int8>,
        maximum_minor -> Nullable<Int8>,
        daily_cap_minor -> Nullable<Int8>,
        monthly_cap_minor -> Nullable<Int8>,
        payment_method_id -> Nullable<Uuid>,
        parked_at -> Nullable<Timestamptz>,
        consecutive_failures -> Int4,
        last_attempted_at -> Nullable<Timestamptz>,
        last_succeeded_at -> Nullable<Timestamptz>,
        suspended_at -> Nullable<Timestamptz>,
        last_error -> Nullable<Text>,
        retry_due_at -> Nullable<Timestamptz>,
        authorization_revision -> Nullable<Text>,
        authorization_actor -> Nullable<Text>,
        authorization_recorded_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        agreed_price_id -> Nullable<Uuid>,
        agreed_unit_price -> Nullable<Numeric>,
        agreed_currency -> Nullable<Text>,
        daily_cap_is_default -> Bool,
        maximum_is_default -> Bool,
        consent_attested_by -> Nullable<Text>,
        consent_attested_at -> Nullable<Timestamptz>,
        consent_attested_revision -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::Xid8;

    customer_credit_entry (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        grant_id -> Uuid,
        kind -> Text,
        amount -> Int8,
        source_id -> Uuid,
        source_kind -> Nullable<Text>,
        invoice_id -> Nullable<Uuid>,
        credit_note_id -> Nullable<Uuid>,
        created_at -> Timestamptz,
        occurred_at -> Timestamptz,
        store_committed_at -> Timestamptz,
        store_xid -> Xid8,
        reason -> Nullable<Text>,
        created_by -> Nullable<Uuid>,
        cost_minor -> Nullable<Int8>,
        payment_movement_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    customer_credit_grant (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        account_id -> Uuid,
        amount -> Int8,
        remaining -> Int8,
        priority -> Int4,
        classification -> Text,
        effective_at -> Timestamptz,
        expires_at -> Nullable<Timestamptz>,
        source_kind -> Text,
        source_id -> Uuid,
        invoice_id -> Nullable<Uuid>,
        line_local_id -> Nullable<Text>,
        credit_note_id -> Nullable<Uuid>,
        reason -> Text,
        reference -> Nullable<Text>,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
        subscription_id -> Nullable<Uuid>,
        application -> Text,
        ends_at -> Nullable<Timestamptz>,
        end_reason -> Nullable<Text>,
        lapses_at -> Nullable<Timestamptz>,
        cost_minor -> Nullable<Int8>,
        cost_currency -> Nullable<Text>,
        rollover -> Nullable<Jsonb>,
        pays_usage_from -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    customer_credit_grant_product (grant_id, product_id) {
        tenant_id -> Uuid,
        grant_id -> Uuid,
        product_id -> Uuid,
    }
}

diesel::table! {
    customer_credit_line_allocation (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        invoice_id -> Uuid,
        credit_note_id -> Nullable<Uuid>,
        grant_id -> Uuid,
        line_local_id -> Nullable<Text>,
        amount -> Int8,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    customer_credit_operation (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        account_id -> Uuid,
        state -> Text,
        namespace -> Text,
        idempotency_key -> Text,
        request_fingerprint -> Bytea,
        amount_minor -> Int8,
        expected_consideration_minor -> Nullable<Int8>,
        consideration_currency -> Nullable<Text>,
        payment_transaction_id -> Nullable<Uuid>,
        invoice_id -> Nullable<Uuid>,
        reason -> Text,
        metadata -> Jsonb,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        settled_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    customer_credit_purchase (id) {
        id -> Uuid,
        created_at -> Timestamp,
        updated_at -> Timestamp,
        amount_cents -> Int8,
        note -> Nullable<Text>,
        expires_at -> Nullable<Timestamptz>,
        invoice_id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        created_by -> Nullable<Uuid>,
        amount_credits -> Nullable<Int8>,
        negotiated_unit_price -> Nullable<Numeric>,
        unit_price_source -> Nullable<Text>,
    }
}

diesel::table! {
    customer_credit_unrecovered (tenant_id, account_id, source_id) {
        tenant_id -> Uuid,
        account_id -> Uuid,
        invoice_id -> Nullable<Uuid>,
        payment_id -> Nullable<Uuid>,
        source_id -> Uuid,
        reported -> Int8,
        notices -> Int4,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    customer_milestone_stamp (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        code -> Text,
        definition_id -> Nullable<Uuid>,
        revision -> Int4,
        occurred_at -> Timestamp,
        source -> Text,
        idempotency_key -> Nullable<Text>,
        properties -> Nullable<Jsonb>,
        created_at -> Timestamp,
        store_committed_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::PaymentMethodTypeEnum;

    customer_payment_method (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        connection_id -> Uuid,
        external_payment_method_id -> Text,
        created_at -> Timestamp,
        updated_at -> Timestamp,
        archived_at -> Nullable<Timestamp>,
        payment_method_type -> PaymentMethodTypeEnum,
        account_number_hint -> Nullable<Text>,
        card_brand -> Nullable<Text>,
        card_last4 -> Nullable<Text>,
        card_exp_month -> Nullable<Int4>,
        card_exp_year -> Nullable<Int4>,
        fingerprint -> Nullable<Text>,
        card_refreshed_at -> Nullable<Timestamptz>,
        saved_for_payment_at -> Nullable<Timestamptz>,
        store_committed_at -> Timestamptz,
    }
}

diesel::table! {
    customer_portal_override (customer_id) {
        customer_id -> Uuid,
        tenant_id -> Uuid,
        actions -> Jsonb,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    datev_debtor (invoicing_entity_id, customer_id) {
        invoicing_entity_id -> Uuid,
        customer_id -> Uuid,
        tenant_id -> Uuid,
        account -> Int8,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    datev_settings (invoicing_entity_id) {
        invoicing_entity_id -> Uuid,
        tenant_id -> Uuid,
        config -> Jsonb,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    data_pipeline_destination (tenant_id) {
        tenant_id -> Uuid,
        endpoint -> Text,
        region -> Text,
        bucket -> Text,
        prefix -> Text,
        path_style -> Bool,
        access_key_id -> Text,
        secret_access_key -> Text,
        enabled -> Bool,
        hour_utc -> Int2,
        next_run_at -> Timestamp,
        verified_at -> Nullable<Timestamp>,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamp,
        updated_at -> Timestamp,
    }
}

diesel::table! {
    data_pipeline_run (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        trigger -> Text,
        started_at -> Timestamp,
        finished_at -> Nullable<Timestamp>,
        succeeded -> Bool,
        error -> Nullable<Text>,
        location -> Nullable<Text>,
        tables -> Jsonb,
        bytes -> Nullable<Int8>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::DeadLetterStatusEnum;

    dead_letter_message (id) {
        id -> Uuid,
        tenant_id -> Nullable<Uuid>,
        queue -> Text,
        pgmq_msg_id -> Int8,
        message -> Nullable<Jsonb>,
        headers -> Nullable<Jsonb>,
        read_ct -> Int4,
        enqueued_at -> Timestamptz,
        dead_lettered_at -> Timestamptz,
        last_error -> Nullable<Text>,
        status -> DeadLetterStatusEnum,
        resolved_at -> Nullable<Timestamptz>,
        resolved_by -> Nullable<Uuid>,
        requeued_pgmq_msg_id -> Nullable<Int8>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    dogfooding_sync_state (stream) {
        stream -> Text,
        cursor_at -> Timestamp,
        cursor_id -> Uuid,
        updated_at -> Timestamp,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::DunningExhaustedActionEnum;

    dunning_policy (tenant_id) {
        tenant_id -> Uuid,
        retry_days -> Array<Nullable<Int4>>,
        exhausted_action -> DunningExhaustedActionEnum,
        updated_at -> Timestamptz,
        gate_open -> Bool,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::EmailKindAudienceModeEnum;

    email_kind_audience (invoicing_entity_id, kind) {
        invoicing_entity_id -> Uuid,
        tenant_id -> Uuid,
        kind -> Text,
        mode -> EmailKindAudienceModeEnum,
        audience -> Jsonb,
        updated_at -> Timestamp,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::EmailSendClaimStateEnum;

    email_send_claim (dedupe_key) {
        dedupe_key -> Text,
        tenant_id -> Uuid,
        state -> EmailSendClaimStateEnum,
        claimed_at -> Timestamp,
        finished_at -> Nullable<Timestamp>,
        sent_email_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::EntitlementEntityTypeEnum;
    use super::sql_types::EntitlementModeEnum;
    use super::sql_types::EntitlementEffectEnum;
    use super::sql_types::EntitlementLevelEnum;
    use super::sql_types::ActorTypeEnum;

    entitlement (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        feature_id -> Uuid,
        entity_id -> Uuid,
        entity_type -> EntitlementEntityTypeEnum,
        mode -> EntitlementModeEnum,
        value -> Jsonb,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        lineage_id -> Uuid,
        lineage_created_at -> Timestamptz,
        lineage_anchor -> Timestamptz,
        effect -> EntitlementEffectEnum,
        level -> EntitlementLevelEnum,
        level_type_id -> Nullable<Uuid>,
        resource_id -> Nullable<Uuid>,
        condition -> Nullable<Jsonb>,
        condition_hash -> Text,
        valid_from -> Nullable<Timestamptz>,
        valid_until -> Nullable<Timestamptz>,
        reason -> Nullable<Text>,
        created_by -> Nullable<Uuid>,
        created_by_kind -> Nullable<ActorTypeEnum>,
        revoked_at -> Nullable<Timestamptz>,
        revoked_by -> Nullable<Uuid>,
        policy_override -> Nullable<Jsonb>,
        v1_resolution -> Bool,
    }
}

diesel::table! {
    entitlement_app_count (tenant_id, customer_id, feature_id, path) {
        tenant_id -> Uuid,
        customer_id -> Uuid,
        feature_id -> Uuid,
        path -> Text,
        resource_id -> Nullable<Uuid>,
        count -> Numeric,
        last_set_value -> Nullable<Numeric>,
        last_set_at -> Nullable<Timestamptz>,
        last_set_key -> Nullable<Text>,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::AppCountOpEnum;

    entitlement_app_count_op (tenant_id, customer_id, feature_id, idempotency_key) {
        tenant_id -> Uuid,
        customer_id -> Uuid,
        feature_id -> Uuid,
        idempotency_key -> Text,
        path -> Text,
        op -> AppCountOpEnum,
        amount -> Numeric,
        at -> Timestamptz,
        result_count -> Numeric,
        request_hash -> Text,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    entitlement_override_notice (lineage_id, valid_until, ended) {
        lineage_id -> Uuid,
        valid_until -> Timestamptz,
        ended -> Bool,
        tenant_id -> Uuid,
        noticed_at -> Timestamptz,
    }
}

diesel::table! {
    entitlement_schedule_cursor (id) {
        id -> Bool,
        checked_until -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::ActorTypeEnum;

    entity_activity (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        entity_type -> Text,
        entity_id -> Uuid,
        activity_type -> Text,
        actor_type -> ActorTypeEnum,
        metadata -> Nullable<Jsonb>,
        occurred_at -> Timestamptz,
        agg_customer_id -> Nullable<Uuid>,
        agg_subscription_id -> Nullable<Uuid>,
        actor_uuid -> Nullable<Uuid>,
        actor_alias -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::EntityListTypeEnum;

    entity_list_view (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        entity_type -> EntityListTypeEnum,
        name -> Text,
        config -> Jsonb,
        shared -> Bool,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamp,
        updated_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::EntityListTypeEnum;

    entity_list_view_default (tenant_id, user_id, entity_type) {
        tenant_id -> Uuid,
        user_id -> Uuid,
        entity_type -> EntityListTypeEnum,
        view_id -> Uuid,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::FeatureTypeEnum;
    use super::sql_types::FeatureStatusEnum;
    use super::sql_types::ConfigValueTypeEnum;
    use super::sql_types::FeatureKindEnum;
    use super::sql_types::FeatureValueTypeEnum;
    use super::sql_types::FeatureLimitCountedByEnum;

    feature (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        product_id -> Nullable<Uuid>,
        name -> Text,
        description -> Nullable<Text>,
        feature_type -> FeatureTypeEnum,
        status -> FeatureStatusEnum,
        metric_id -> Nullable<Uuid>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        code -> Text,
        config_options -> Nullable<Array<Nullable<Text>>>,
        config_value_type -> Nullable<ConfigValueTypeEnum>,
        kind -> FeatureKindEnum,
        value_type -> Nullable<FeatureValueTypeEnum>,
        unit -> Nullable<Text>,
        number_higher_is_better -> Bool,
        select_options -> Nullable<Jsonb>,
        select_ordered -> Bool,
        limit_counted_by -> Nullable<FeatureLimitCountedByEnum>,
        level_resource_type_id -> Nullable<Uuid>,
        policy -> Nullable<Jsonb>,
        credit_unit_id -> Nullable<Uuid>,
        custom_properties -> Jsonb,
        group_name -> Nullable<Text>,
    }
}

diesel::table! {
    feature_quantity_limit (feature_id) {
        feature_id -> Uuid,
        managed_quantity_id -> Uuid,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::FeatureRequestSourceEnum;
    use super::sql_types::ActorTypeEnum;
    use super::sql_types::FeatureRequestStatusEnum;

    feature_request (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        subscription_id -> Nullable<Uuid>,
        resource_id -> Nullable<Uuid>,
        license_id -> Nullable<Uuid>,
        source -> FeatureRequestSourceEnum,
        message -> Text,
        requested_by -> Nullable<Text>,
        created_by -> Nullable<Uuid>,
        created_by_kind -> Nullable<ActorTypeEnum>,
        status -> FeatureRequestStatusEnum,
        resolution_note -> Nullable<Text>,
        resolved_at -> Nullable<Timestamptz>,
        resolved_by -> Nullable<Uuid>,
        resolved_by_kind -> Nullable<ActorTypeEnum>,
        customer_message -> Nullable<Text>,
        customer_notified_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    feature_request_item (id) {
        id -> Uuid,
        feature_request_id -> Uuid,
        tenant_id -> Uuid,
        feature_id -> Nullable<Uuid>,
        plan_id -> Nullable<Uuid>,
        add_on_id -> Nullable<Uuid>,
        product_id -> Nullable<Uuid>,
        position -> Int2,
        requested_value -> Nullable<Text>,
        trial_days -> Nullable<Int4>,
        entitlement_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    historical_rates_from_usd (id) {
        id -> Uuid,
        date -> Date,
        rates -> Jsonb,
        updated_at -> Timestamp,
    }
}

diesel::table! {
    instance_license (id) {
        id -> Bool,
        instance_id -> Uuid,
        signing_key -> Text,
        refresh_token -> Nullable<Text>,
        license_token -> Nullable<Text>,
        refreshed_at -> Nullable<Timestamp>,
        last_error -> Nullable<Text>,
        purchase_started_at -> Nullable<Timestamp>,
        created_at -> Timestamp,
        updated_at -> Timestamp,
        next_refresh_at -> Nullable<Timestamp>,
        refresh_failures -> Int4,
        revoked_at -> Nullable<Timestamp>,
        clock_offset_micros -> Int8,
        clock_advancing_to -> Nullable<Timestamp>,
        clock_unsettled_days -> Array<Timestamp>,
    }
}

diesel::table! {
    instance_telemetry (id) {
        id -> Bool,
        instance_id -> Uuid,
        installed_at -> Timestamp,
        first_version -> Text,
        last_sent_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::InvoiceStatusEnum;
    use super::sql_types::InvoiceType;
    use super::sql_types::InvoicePaymentStatus;
    use super::sql_types::EInvoicingStatusEnum;
    use super::sql_types::Xid8;

    invoice (id) {
        id -> Uuid,
        status -> InvoiceStatusEnum,
        created_at -> Timestamptz,
        updated_at -> Nullable<Timestamptz>,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        subscription_id -> Nullable<Uuid>,
        currency -> Text,
        line_items -> Jsonb,
        data_updated_at -> Nullable<Timestamp>,
        invoice_date -> Date,
        total -> Int8,
        plan_version_id -> Nullable<Uuid>,
        invoice_type -> InvoiceType,
        finalized_at -> Nullable<Timestamp>,
        net_terms -> Int4,
        memo -> Nullable<Text>,
        reference -> Nullable<Text>,
        invoice_number -> Text,
        tax_amount -> Int8,
        plan_name -> Nullable<Text>,
        due_at -> Nullable<Timestamp>,
        customer_details -> Jsonb,
        amount_due -> Int8,
        subtotal -> Int8,
        applied_credits -> Int8,
        seller_details -> Jsonb,
        xml_document_id -> Nullable<Uuid>,
        pdf_document_id -> Nullable<Uuid>,
        conn_meta -> Nullable<Jsonb>,
        auto_advance -> Bool,
        payment_status -> InvoicePaymentStatus,
        paid_at -> Nullable<Timestamptz>,
        discount -> Int8,
        purchase_order -> Nullable<Text>,
        coupons -> Jsonb,
        tax_breakdown -> Jsonb,
        manual -> Bool,
        voided_at -> Nullable<Timestamp>,
        marked_as_uncollectible_at -> Nullable<Timestamp>,
        invoicing_entity_id -> Uuid,
        parent_invoice_id -> Nullable<Uuid>,
        consolidated_into_invoice_id -> Nullable<Uuid>,
        annexes -> Jsonb,
        store_committed_at -> Timestamptz,
        custom_properties -> Jsonb,
        cycle_index -> Nullable<Int4>,
        manually_edited_at -> Nullable<Timestamp>,
        customer_details_overridden_at -> Nullable<Timestamp>,
        billing_period_start -> Date,
        einvoicing_status -> Nullable<EInvoicingStatusEnum>,
        einvoicing_report -> Nullable<Jsonb>,
        tax_inclusive -> Bool,
        auto_charge_requested_at -> Nullable<Timestamp>,
        promotional_credits -> Int8,
        store_xid -> Nullable<Xid8>,
        payment_disputed_at -> Nullable<Timestamp>,
        delivery_held_at -> Nullable<Timestamptz>,
        finalize_after -> Nullable<Timestamp>,
        next_payment_attempt_at -> Nullable<Timestamp>,
        waived_at -> Nullable<Timestamp>,
        carried_balance -> Int8,
        auto_collection -> Bool,
        due_date_overridden_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::InvoiceAnnexKindEnum;

    invoice_annex_template (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        name -> Text,
        kind -> InvoiceAnnexKindEnum,
        definition -> Jsonb,
        created_at -> Timestamp,
        updated_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    invoice_carry_forward (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        invoicing_entity_id -> Uuid,
        currency -> Text,
        amount -> Int8,
        source_invoice_id -> Uuid,
        applied_invoice_id -> Nullable<Uuid>,
        applied_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    invoice_claims_moved (invoice_id) {
        invoice_id -> Uuid,
        tenant_id -> Uuid,
        moved_at -> Timestamp,
    }
}

diesel::table! {
    invoice_dunning_cancel (invoice_id) {
        invoice_id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        subscription_id -> Uuid,
        cancel_at -> Timestamp,
        attempts -> Int4,
    }
}

diesel::table! {
    invoice_finalize_failure (invoice_id) {
        invoice_id -> Uuid,
        tenant_id -> Uuid,
        reason -> Text,
        error -> Text,
        attempts -> Int4,
        first_failed_at -> Timestamptz,
        last_failed_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::ReminderStateEnum;
    use super::sql_types::ReminderNotEnrolledReasonEnum;
    use super::sql_types::ReminderEnrolledViaEnum;
    use super::sql_types::ReminderStopReasonEnum;

    invoice_payment_reminder (invoice_id) {
        invoice_id -> Uuid,
        tenant_id -> Uuid,
        state -> ReminderStateEnum,
        not_enrolled_reason -> Nullable<ReminderNotEnrolledReasonEnum>,
        resolved_at -> Timestamp,
        generation -> Int4,
        sequence_id -> Nullable<Uuid>,
        enrolled_via -> Nullable<ReminderEnrolledViaEnum>,
        enrolled_at -> Nullable<Timestamp>,
        last_offset_days -> Nullable<Int4>,
        next_reminder_at -> Nullable<Timestamp>,
        paused_until -> Nullable<Timestamp>,
        stopped_at -> Nullable<Timestamp>,
        stop_reason -> Nullable<ReminderStopReasonEnum>,
        completed_at -> Nullable<Timestamp>,
        ended_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    use diesel::sql_types::*;

    invoice_usage_not_captured (tenant_id, invoice_id, line_id) {
        tenant_id -> Uuid,
        invoice_id -> Uuid,
        line_id -> Text,
        metric_id -> Uuid,
        reason -> Text,
        recorded_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;

    invoice_usage_snapshot (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        invoice_id -> Uuid,
        line_id -> Text,
        metric_id -> Uuid,
        definition_hash -> Text,
        rated_dimensions -> Jsonb,
        usage_scope -> Jsonb,
        window_start -> Timestamp,
        window_end -> Timestamp,
        group_key -> Jsonb,
        aggregate -> Numeric,
        read_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::TaxResolverEnum;
    use super::sql_types::EInvoicingFormatEnum;

    invoicing_entity (id) {
        id -> Uuid,
        is_default -> Bool,
        legal_name -> Text,
        invoice_number_pattern -> Text,
        next_invoice_number -> Int8,
        next_credit_note_number -> Int8,
        grace_period_hours -> Int4,
        net_terms -> Int4,
        invoice_footer_info -> Nullable<Text>,
        invoice_footer_legal -> Nullable<Text>,
        logo_attachment_id -> Nullable<Uuid>,
        brand_color -> Nullable<Text>,
        address_line1 -> Nullable<Text>,
        address_line2 -> Nullable<Text>,
        #[max_length = 50]
        zip_code -> Nullable<Varchar>,
        state -> Nullable<Text>,
        city -> Nullable<Text>,
        vat_number -> Nullable<Text>,
        country -> Text,
        #[max_length = 50]
        accounting_currency -> Varchar,
        tenant_id -> Uuid,
        card_provider_id -> Nullable<Uuid>,
        bank_account_id -> Nullable<Uuid>,
        direct_debit_provider_id -> Nullable<Uuid>,
        tax_resolver -> TaxResolverEnum,
        consolidate_recurring_invoices -> Bool,
        portal_theme_mode -> Nullable<Text>,
        portal_roundness -> Nullable<Text>,
        require_vies_valid_for_reverse_charge -> Bool,
        invoicing_language -> Nullable<Text>,
        invoice_footer_translations -> Jsonb,
        default_tax_category_id -> Nullable<Uuid>,
        tax_provider_id -> Nullable<Uuid>,
        einvoicing_format -> Nullable<EInvoicingFormatEnum>,
        legal_number -> Nullable<Text>,
        credit_note_number_pattern -> Text,
        customer_locale -> Nullable<Text>,
        customer_extra_locales -> Array<Nullable<Text>>,
        brand_color_light -> Nullable<Text>,
        contact_name -> Nullable<Text>,
        contact_phone -> Nullable<Text>,
        contact_email -> Nullable<Text>,
        portal_credit_top_up_enabled -> Bool,
        portal_auto_top_up_enabled -> Bool,
        portal_spend_limits_enabled -> Bool,
        portal_spend_limit_stops -> Bool,
        require_billing_information -> Bool,
        min_charge_amount -> Nullable<Int8>,
        electronic_address_scheme -> Nullable<Text>,
        electronic_address -> Nullable<Text>,
        timezone -> Text,
    }
}

diesel::table! {
    invoicing_entity_email_settings (invoicing_entity_id) {
        invoicing_entity_id -> Uuid,
        tenant_id -> Uuid,
        sender_name -> Nullable<Text>,
        reply_to -> Nullable<Text>,
        bcc -> Array<Nullable<Text>>,
        disabled_kinds -> Array<Nullable<Text>>,
        timezone -> Nullable<Text>,
        reminder_send_hour -> Int2,
        created_at -> Timestamp,
        updated_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    issued_license (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        subscription_id -> Nullable<Uuid>,
        auto_issued -> Bool,
        status -> Text,
        instance_id -> Nullable<Text>,
        instance_public_key -> Nullable<Text>,
        activation_code_encrypted -> Nullable<Text>,
        token_hash -> Text,
        previous_token_hash -> Nullable<Text>,
        previous_token_valid_until -> Nullable<Timestamp>,
        validity_days -> Int4,
        last_refreshed_at -> Nullable<Timestamp>,
        created_at -> Timestamp,
        revoked_at -> Nullable<Timestamp>,
        revoked_immediately -> Bool,
        offline -> Bool,
        token_generation -> Int4,
        holder_session -> Nullable<Text>,
        contender_session -> Nullable<Text>,
        contender_since -> Nullable<Timestamp>,
        contender_seen_at -> Nullable<Timestamp>,
        contender_url -> Nullable<Text>,
        stats_reported_through -> Nullable<Date>,
        ephemeral_hours -> Nullable<Int4>,
        metadata -> Jsonb,
    }
}

diesel::table! {
    issued_license_ephemeral_activation (issued_license_id, instance_id) {
        issued_license_id -> Uuid,
        instance_id -> Text,
        activated_at -> Timestamp,
        expires_at -> Timestamp,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::JournalEntryKindEnum;
    use super::sql_types::JournalEntryStatusEnum;

    journal_entry (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        invoicing_entity_id -> Uuid,
        period -> Date,
        kind -> JournalEntryKindEnum,
        status -> JournalEntryStatusEnum,
        posting_date -> Date,
        functional_currency -> Text,
        memo -> Text,
        created_by -> Nullable<Uuid>,
        approved_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
        posted_at -> Nullable<Timestamptz>,
        exported_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::LedgerAccountRoleEnum;
    use super::sql_types::RevrecPoolEnum;

    journal_line (id) {
        id -> Uuid,
        entry_id -> Uuid,
        invoicing_entity_id -> Uuid,
        ledger_account_id -> Uuid,
        role -> Nullable<LedgerAccountRoleEnum>,
        customer_id -> Nullable<Uuid>,
        currency -> Text,
        pool -> RevrecPoolEnum,
        contract_id -> Nullable<Uuid>,
        product_id -> Nullable<Uuid>,
        amount -> Int8,
        functional_amount -> Int8,
    }
}

diesel::table! {
    ledger_account (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        invoicing_entity_id -> Uuid,
        code -> Text,
        name -> Text,
        archived_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::LedgerAccountRoleEnum;

    ledger_account_mapping (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        invoicing_entity_id -> Uuid,
        role -> LedgerAccountRoleEnum,
        product_id -> Nullable<Uuid>,
        ledger_account_id -> Uuid,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    license_signing_key (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        kid -> Text,
        public_key_pem -> Text,
        private_key_encrypted -> Nullable<Text>,
        created_at -> Timestamp,
        retired_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    licensing_endpoint (tenant_id) {
        tenant_id -> Uuid,
        slug -> Text,
        created_at -> Timestamp,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::QuantityIncreaseEnum;
    use super::sql_types::QuantityDecreaseEnum;

    managed_quantity (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        code -> Text,
        name -> Text,
        on_increase -> QuantityIncreaseEnum,
        on_decrease -> QuantityDecreaseEnum,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        archived_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::MetricTargetPeriodGrainEnum;

    metric_target (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        metric_key -> Text,
        cohort -> Nullable<Jsonb>,
        scope_label -> Nullable<Text>,
        owner_user_id -> Nullable<Uuid>,
        period_grain -> MetricTargetPeriodGrainEnum,
        period_start -> Date,
        target_value -> Numeric,
        currency -> Nullable<Text>,
        created_at -> Timestamp,
        updated_at -> Nullable<Timestamp>,
        final_value -> Nullable<Float8>,
        finalized_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::MetricTargetChangeKindEnum;

    metric_target_change (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        metric_target_id -> Uuid,
        kind -> MetricTargetChangeKindEnum,
        imported -> Bool,
        actor_user_id -> Nullable<Uuid>,
        before -> Nullable<Jsonb>,
        after -> Nullable<Jsonb>,
        created_at -> Timestamp,
    }
}

diesel::table! {
    metric_target_snapshot (metric_target_id, snapshot_date) {
        metric_target_id -> Uuid,
        snapshot_date -> Date,
        tenant_id -> Uuid,
        actual -> Nullable<Float8>,
        projected -> Nullable<Float8>,
        expected -> Nullable<Float8>,
        status -> Text,
        scheduled_count -> Int4,
        reconstructed -> Bool,
        created_at -> Timestamp,
    }
}

diesel::table! {
    migration_campaign (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        source_id -> Uuid,
        name -> Text,
        is_default -> Bool,
        status -> Text,
        audience_filter -> Jsonb,
        audience_live -> Bool,
        starts_at -> Nullable<Timestamptz>,
        timezone -> Text,
        window_start_hour -> Int2,
        window_end_hour -> Int2,
        window_days -> Array<Nullable<Int2>>,
        reminder_offsets -> Array<Nullable<Int4>>,
        max_emails -> Int4,
        min_gap_days -> Int4,
        deadline_offset_days -> Int4,
        deadline_outcome -> Text,
        max_per_hour -> Int4,
        max_per_day -> Int4,
        created_by -> Nullable<Uuid>,
        updated_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        started_at -> Nullable<Timestamptz>,
        paused_at -> Nullable<Timestamptz>,
        cancelled_at -> Nullable<Timestamptz>,
        completed_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    migration_campaign_member (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        campaign_id -> Uuid,
        migration_customer_id -> Uuid,
        status -> Text,
        joined_via -> Text,
        deadline -> Nullable<Date>,
        emails_sent -> Int4,
        last_emailed_at -> Nullable<Timestamptz>,
        next_send_at -> Nullable<Timestamptz>,
        first_opened_at -> Nullable<Timestamptz>,
        last_opened_at -> Nullable<Timestamptz>,
        card_added_at -> Nullable<Timestamptz>,
        outcome -> Nullable<Text>,
        outcome_applied_at -> Nullable<Timestamptz>,
        excluded_by -> Nullable<Uuid>,
        excluded_reason -> Nullable<Text>,
        stop_token -> Nullable<Text>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    migration_campaign_send (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        member_id -> Uuid,
        step -> Int4,
        queued_at -> Timestamptz,
        sent_at -> Nullable<Timestamptz>,
        skip_reason -> Nullable<Text>,
    }
}

diesel::table! {
    migration_customer (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        source_id -> Uuid,
        external_id -> Text,
        name -> Text,
        email -> Nullable<Text>,
        country -> Nullable<Text>,
        address -> Jsonb,
        tax_id -> Nullable<Text>,
        is_company -> Bool,
        payment_method -> Nullable<Jsonb>,
        customer_id -> Nullable<Uuid>,
        data -> Jsonb,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        payment_method_check -> Nullable<Text>,
        payment_method_check_reason -> Nullable<Text>,
        payment_method_checked_at -> Nullable<Timestamptz>,
        reminders_stopped_at -> Nullable<Timestamptz>,
        meteroid_pushed -> Nullable<Jsonb>,
    }
}

diesel::table! {
    migration_event (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        source_id -> Uuid,
        migration_subscription_id -> Nullable<Uuid>,
        kind -> Text,
        message -> Text,
        actor_kind -> Text,
        actor_id -> Nullable<Uuid>,
        metadata -> Jsonb,
        created_at -> Timestamptz,
        campaign_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    migration_price_mapping (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        source_id -> Uuid,
        external_product_id -> Text,
        external_product_name -> Text,
        external_price_id -> Text,
        external_price_name -> Text,
        unit_amount -> Nullable<Int8>,
        currency -> Text,
        billing_interval -> Text,
        interval_count -> Int4,
        usage_based -> Bool,
        pricing_scheme -> Text,
        data -> Jsonb,
        status -> Text,
        plan_id -> Nullable<Uuid>,
        plan_version_id -> Nullable<Uuid>,
        price_component_id -> Nullable<Uuid>,
        price_mode -> Text,
        confidence -> Float4,
        note -> Nullable<Text>,
        confirmed_by -> Nullable<Uuid>,
        confirmed_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    migration_shadow_period (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        migration_subscription_id -> Uuid,
        source_invoice_id -> Uuid,
        period_start -> Date,
        period_end -> Date,
        currency -> Text,
        source_subtotal -> Int8,
        source_discount -> Int8,
        source_tax -> Int8,
        source_total -> Int8,
        meteroid_subtotal -> Int8,
        meteroid_discount -> Int8,
        meteroid_tax -> Int8,
        meteroid_total -> Int8,
        drift -> Int8,
        buckets -> Jsonb,
        lines -> Jsonb,
        outcome -> Text,
        detail -> Nullable<Text>,
        computed_at -> Timestamptz,
    }
}

diesel::table! {
    migration_source (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        kind -> Text,
        name -> Text,
        live_mode -> Bool,
        external_account_id -> Nullable<Text>,
        credentials -> Nullable<Text>,
        default_currency -> Text,
        invoicing_entity_id -> Nullable<Uuid>,
        sync_requested_at -> Nullable<Timestamptz>,
        sync_started_at -> Nullable<Timestamptz>,
        sync_finished_at -> Nullable<Timestamptz>,
        sync_error -> Nullable<Text>,
        sync_stats -> Jsonb,
        auto_cutover -> Bool,
        drift_tolerance_amount -> Int8,
        drift_tolerance_bps -> Int4,
        min_clean_periods -> Int4,
        backtest_periods -> Int4,
        max_shadow_days -> Nullable<Int4>,
        compare_tax -> Bool,
        require_payment_method -> Bool,
        cutover_lead_hours -> Int4,
        bucket_tolerances -> Jsonb,
        plan_overrides -> Jsonb,
        breach_action -> Text,
        usage_from -> Text,
        paused -> Bool,
        cutover_deadline -> Nullable<Date>,
        readiness_confirmed_at -> Nullable<Timestamptz>,
        readiness_confirmed_by -> Nullable<Uuid>,
        upload -> Nullable<Jsonb>,
        archived_at -> Nullable<Timestamptz>,
        created_by -> Uuid,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        request_id -> Nullable<Text>,
        readiness_confirmed_checks -> Array<Nullable<Text>>,
    }
}

diesel::table! {
    migration_source_invoice (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        source_id -> Uuid,
        migration_subscription_id -> Uuid,
        external_id -> Text,
        billing_reason -> Text,
        status -> Text,
        currency -> Text,
        subtotal -> Int8,
        discount -> Int8,
        tax -> Int8,
        total -> Int8,
        refunded -> Int8,
        issued_at -> Timestamptz,
        period_start -> Date,
        period_end -> Date,
        lines -> Jsonb,
        data -> Jsonb,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    migration_subscription (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        source_id -> Uuid,
        external_id -> Text,
        external_customer_id -> Text,
        migration_customer_id -> Nullable<Uuid>,
        external_price_id -> Nullable<Text>,
        external_item_id -> Nullable<Text>,
        quantity -> Int4,
        currency -> Text,
        source_status -> Text,
        product_name -> Text,
        price_name -> Text,
        mrr -> Int8,
        billing_anchor -> Nullable<Int4>,
        started_at -> Timestamptz,
        current_period_start -> Nullable<Timestamptz>,
        current_period_end -> Nullable<Timestamptz>,
        trial_ends_at -> Nullable<Timestamptz>,
        ends_at -> Nullable<Timestamptz>,
        usage_based -> Bool,
        card_brand -> Nullable<Text>,
        card_last_four -> Nullable<Text>,
        payment_processor -> Nullable<Text>,
        items -> Jsonb,
        discount -> Nullable<Jsonb>,
        data -> Jsonb,
        state -> Text,
        state_reason -> Nullable<Text>,
        state_changed_at -> Timestamptz,
        clean_periods -> Int4,
        compared_periods -> Int4,
        last_drift -> Nullable<Int8>,
        shadow_stale -> Bool,
        hold_reason -> Nullable<Text>,
        held_by -> Nullable<Uuid>,
        held_at -> Nullable<Timestamptz>,
        drift_accepted_through -> Nullable<Date>,
        exclude_auto_cutover -> Bool,
        drift_tolerance_override -> Nullable<Int8>,
        approved_by -> Nullable<Uuid>,
        approved_at -> Nullable<Timestamptz>,
        cutover_at -> Nullable<Timestamptz>,
        cutover_started_at -> Nullable<Timestamptz>,
        source_cancelled_at -> Nullable<Timestamptz>,
        manual_cancel_confirmed_at -> Nullable<Timestamptz>,
        cutover_completed_at -> Nullable<Timestamptz>,
        cutover_error -> Nullable<Text>,
        cutover_attempts -> Int4,
        subscription_id -> Nullable<Uuid>,
        payment_method_strategy -> Text,
        payment_method_requested_at -> Nullable<Timestamptz>,
        imported_at -> Timestamptz,
        last_seen_at -> Timestamptz,
        updated_at -> Timestamptz,
        resume_at_source_by -> Nullable<Timestamptz>,
        payment_method_held -> Bool,
        payment_method_waived -> Bool,
        pending_change -> Nullable<Text>,
    }
}

diesel::table! {
    migration_usage_snapshot (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        migration_subscription_id -> Uuid,
        period_start -> Date,
        period_end -> Date,
        quantity -> Numeric,
        captured_at -> Timestamptz,
    }
}

diesel::table! {
    milestone_definition (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        code -> Text,
        name -> Text,
        description -> Nullable<Text>,
        kind -> Text,
        config -> Jsonb,
        revision -> Int4,
        archived_at -> Nullable<Timestamp>,
        created_at -> Timestamp,
        updated_at -> Timestamp,
    }
}

diesel::table! {
    named_portal_policy (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        name -> Text,
        built_in -> Nullable<Text>,
        actions -> Jsonb,
        increase_payment -> Text,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::ChannelTypeEnum;

    notification_channel (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        name -> Text,
        channel_type -> ChannelTypeEnum,
        config -> Jsonb,
        disabled -> Bool,
        created_at -> Timestamp,
        updated_at -> Nullable<Timestamp>,
        archived_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    notification_delivery (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        channel_id -> Uuid,
        source -> Text,
        source_id -> Nullable<Uuid>,
        title -> Text,
        succeeded -> Bool,
        attempts -> Int2,
        error -> Nullable<Text>,
        created_at -> Timestamp,
    }
}

diesel::table! {
    oauth_authorization_code (id) {
        id -> Uuid,
        code_hash -> Text,
        grant_id -> Uuid,
        redirect_uri -> Text,
        code_challenge -> Text,
        scopes -> Array<Nullable<Text>>,
        expires_at -> Timestamptz,
        used_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    oauth_client (id) {
        id -> Uuid,
        client_id -> Text,
        client_secret_hash -> Nullable<Text>,
        client_name -> Text,
        client_uri -> Nullable<Text>,
        logo_uri -> Nullable<Text>,
        redirect_uris -> Array<Nullable<Text>>,
        registration -> Text,
        created_at -> Timestamptz,
        refreshed_at -> Timestamptz,
        last_used_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    oauth_grant (id) {
        id -> Uuid,
        client_id -> Uuid,
        user_id -> Uuid,
        organization_id -> Uuid,
        tenant_id -> Uuid,
        resource -> Text,
        scopes -> Array<Nullable<Text>>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        last_used_at -> Nullable<Timestamptz>,
        revoked_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    oauth_token (id) {
        id -> Uuid,
        grant_id -> Uuid,
        kind -> Text,
        token_hash -> Text,
        family_id -> Uuid,
        scopes -> Array<Nullable<Text>>,
        expires_at -> Timestamptz,
        used_at -> Nullable<Timestamptz>,
        revoked_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    oauth_verifier (id) {
        id -> Uuid,
        csrf_token -> Text,
        pkce_verifier -> Text,
        created_at -> Timestamp,
        data -> Nullable<Jsonb>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::ActorTypeEnum;

    offer_application (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        offer_id -> Uuid,
        customer_id -> Uuid,
        subscription_id -> Uuid,
        coupon_id -> Nullable<Uuid>,
        source -> Text,
        start_on -> Date,
        billing_start_on -> Date,
        applied_at -> Timestamp,
        actor_type -> ActorTypeEnum,
        actor_uuid -> Nullable<Uuid>,
        actor_alias -> Nullable<Text>,
        started_at -> Nullable<Timestamp>,
        withdrawn_at -> Nullable<Timestamp>,
        grant_ids -> Array<Nullable<Uuid>>,
        ends_on -> Nullable<Date>,
        phase_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    offer_application_item (kind, target_id) {
        application_id -> Uuid,
        grant_id -> Uuid,
        tenant_id -> Uuid,
        kind -> Text,
        target_id -> Uuid,
        created_at -> Timestamp,
        ended_at -> Nullable<Timestamp>,
        ends_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    offer_grant (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        offer_id -> Uuid,
        seq -> Int4,
        kind -> Text,
        anchor -> Text,
        duration_kind -> Text,
        duration_value -> Nullable<Int4>,
        coupon_id -> Nullable<Uuid>,
        feature_id -> Nullable<Uuid>,
        entitlement -> Nullable<Jsonb>,
        add_on_id -> Nullable<Uuid>,
        quantity -> Nullable<Int4>,
        add_on_end -> Nullable<Text>,
        removed_at -> Nullable<Timestamp>,
        created_at -> Timestamp,
    }
}

diesel::table! {
    one_off_pass (name) {
        name -> Text,
        completed_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::ActorTypeEnum;

    org_security_audit_log (id) {
        id -> Uuid,
        organization_id -> Uuid,
        event_type -> Text,
        actor_type -> ActorTypeEnum,
        actor_id -> Nullable<Uuid>,
        actor_email -> Nullable<Text>,
        target_user_id -> Nullable<Uuid>,
        target_email -> Nullable<Text>,
        metadata -> Nullable<Jsonb>,
        ip_address -> Nullable<Text>,
        user_agent -> Nullable<Text>,
        ua_browser -> Nullable<Text>,
        ua_os -> Nullable<Text>,
        ua_device -> Nullable<Text>,
        occurred_at -> Timestamptz,
    }
}

diesel::table! {
    organization (id) {
        id -> Uuid,
        trade_name -> Text,
        slug -> Text,
        created_at -> Timestamp,
        archived_at -> Nullable<Timestamp>,
        default_country -> Text,
        is_express -> Bool,
        mfa_required -> Bool,
        created_by -> Nullable<Uuid>,
    }
}

diesel::table! {
    organization_domain (id) {
        id -> Uuid,
        organization_id -> Uuid,
        domain -> Text,
        verification_token -> Text,
        verified_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
        last_checked_at -> Nullable<Timestamptz>,
        check_failing_since -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::OrganizationUserRole;

    organization_invite (id) {
        id -> Uuid,
        organization_id -> Uuid,
        invited_email -> Text,
        invited_by -> Uuid,
        role -> OrganizationUserRole,
        created_at -> Timestamptz,
        expires_at -> Timestamptz,
        accepted_at -> Nullable<Timestamptz>,
        revoked_at -> Nullable<Timestamptz>,
        role_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::OrganizationUserRole;

    organization_member (user_id, organization_id) {
        user_id -> Uuid,
        organization_id -> Uuid,
        role -> OrganizationUserRole,
        role_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::MilestoneEnum;

    organization_milestone (organization_id, milestone) {
        organization_id -> Uuid,
        milestone -> MilestoneEnum,
        occurred_at -> Timestamp,
        tenant_id -> Nullable<Uuid>,
        created_at -> Timestamp,
        id -> Uuid,
        production_occurred_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    organization_sso_connection (id) {
        id -> Uuid,
        organization_id -> Uuid,
        provider -> Text,
        domains -> Array<Nullable<Text>>,
        issuer_url -> Text,
        authorize_url -> Text,
        token_url -> Text,
        userinfo_url -> Text,
        client_id -> Text,
        client_secret -> Text,
        scopes -> Text,
        enabled -> Bool,
        enforced -> Bool,
        jit_provisioning -> Bool,
        created_at -> Timestamptz,
        updated_at -> Nullable<Timestamptz>,
        created_by -> Nullable<Uuid>,
    }
}

diesel::table! {
    outbox_event (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        aggregate_id -> Text,
        aggregate_type -> Text,
        event_type -> Text,
        payload -> Nullable<Jsonb>,
        created_at -> Timestamp,
    }
}

diesel::table! {
    password_reset_token (id) {
        id -> Uuid,
        user_id -> Uuid,
        token_hash -> Text,
        created_at -> Timestamptz,
        expires_at -> Timestamptz,
        consumed_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    payment_fee_rule (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        connector_id -> Nullable<Uuid>,
        bps -> Int4,
        fixed_minor -> Int8,
        fixed_currency -> Nullable<Text>,
        effective_from -> Date,
        created_at -> Timestamptz,
        archived_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    payment_method_expiry_notice (payment_method_id, exp_year, exp_month) {
        payment_method_id -> Uuid,
        tenant_id -> Uuid,
        exp_year -> Int4,
        exp_month -> Int4,
        notified_at -> Timestamptz,
        told -> Bool,
        failed_attempts -> Int4,
    }
}

diesel::table! {
    payment_reminder_sequence (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        invoicing_entity_id -> Uuid,
        name -> Text,
        position -> Int4,
        enabled -> Bool,
        audience -> Nullable<Jsonb>,
        created_at -> Timestamp,
        updated_at -> Nullable<Timestamp>,
        archived_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::PaymentReminderStepActionEnum;

    payment_reminder_step (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        sequence_id -> Uuid,
        offset_days -> Int4,
        action -> PaymentReminderStepActionEnum,
        content -> Jsonb,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::ReversalKindEnum;
    use super::sql_types::Xid8;

    payment_reversal_movement (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        payment_transaction_id -> Uuid,
        invoice_id -> Nullable<Uuid>,
        customer_id -> Uuid,
        disputed -> Bool,
        amount -> Int8,
        excess -> Int8,
        reversal_kind -> Nullable<ReversalKindEnum>,
        provider_ref -> Nullable<Text>,
        occurred_at -> Timestamp,
        created_at -> Timestamp,
        store_xid -> Xid8,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::PaymentStatusEnum;
    use super::sql_types::PaymentTypeEnum;
    use super::sql_types::ReversalKindEnum;
    use super::sql_types::RefundModeEnum;
    use super::sql_types::DeclineKindEnum;

    payment_transaction (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        invoice_id -> Nullable<Uuid>,
        provider_transaction_id -> Nullable<Text>,
        processed_at -> Nullable<Timestamp>,
        refunded_at -> Nullable<Timestamp>,
        amount -> Int8,
        currency -> Text,
        payment_method_id -> Nullable<Uuid>,
        status -> PaymentStatusEnum,
        payment_type -> PaymentTypeEnum,
        error_type -> Nullable<Text>,
        receipt_pdf_id -> Nullable<Uuid>,
        checkout_session_id -> Nullable<Uuid>,
        pending_plan_version_id -> Nullable<Uuid>,
        store_committed_at -> Timestamptz,
        initiated_by_customer_id -> Nullable<Uuid>,
        created_at -> Timestamptz,
        next_action -> Nullable<Jsonb>,
        amount_refunded -> Int8,
        pending_provider_intent_id -> Nullable<Text>,
        pending_connection_id -> Nullable<Uuid>,
        amount_reversed -> Int8,
        reversal_kind -> Nullable<ReversalKindEnum>,
        reversal_reason -> Nullable<Text>,
        parent_transaction_id -> Nullable<Uuid>,
        credit_note_id -> Nullable<Uuid>,
        refund_mode -> Nullable<RefundModeEnum>,
        last_reconciled_at -> Nullable<Timestamptz>,
        decline_kind -> Nullable<DeclineKindEnum>,
        amount_disputed -> Int8,
        amount_reversed_excess -> Int8,
        refund_excess -> Int8,
        charge_attempt -> Nullable<Jsonb>,
        accepted_at -> Nullable<Timestamptz>,
        settlement_applied_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::PlanTypeEnum;
    use super::sql_types::PlanStatusEnum;

    plan (id) {
        id -> Uuid,
        name -> Text,
        description -> Nullable<Text>,
        created_at -> Timestamp,
        updated_at -> Nullable<Timestamp>,
        archived_at -> Nullable<Timestamp>,
        tenant_id -> Uuid,
        product_family_id -> Uuid,
        plan_type -> PlanTypeEnum,
        status -> PlanStatusEnum,
        active_version_id -> Nullable<Uuid>,
        draft_version_id -> Nullable<Uuid>,
        self_service_rank -> Nullable<Int4>,
        store_committed_at -> Timestamptz,
        issues_license -> Bool,
        pricing_tagline -> Nullable<Text>,
        pricing_popular -> Bool,
        pricing_cta_label -> Nullable<Text>,
        pricing_highlights -> Jsonb,
        eligibility -> Nullable<Jsonb>,
        pricing_sales_led -> Bool,
        pricing_hide_price -> Bool,
        pricing_contact_url -> Nullable<Text>,
        pricing_product_order -> Array<Nullable<Uuid>>,
        pricing_hidden_product_ids -> Array<Nullable<Uuid>>,
        code -> Text,
        sold_for_resource_type_id -> Nullable<Uuid>,
        trial_offer_id -> Nullable<Uuid>,
        pricing_unlisted -> Bool,
        pricing_custom_prices -> Jsonb,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::BillingCycleAlignmentEnum;

    plan_change_settings (tenant_id) {
        tenant_id -> Uuid,
        period_change_alignment -> BillingCycleAlignmentEnum,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    plan_component_price (plan_component_id, option_id, price_id) {
        plan_component_id -> Uuid,
        price_id -> Uuid,
        option_id -> Uuid,
    }
}

diesel::table! {
    plan_portal_policy (plan_id) {
        plan_id -> Uuid,
        tenant_id -> Uuid,
        portal_policy_id -> Uuid,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::CreditExhaustedRuleEnum;

    plan_version (id) {
        id -> Uuid,
        is_draft_version -> Bool,
        plan_id -> Uuid,
        version -> Int4,
        tenant_id -> Uuid,
        period_start_day -> Nullable<Int2>,
        net_terms -> Int4,
        currency -> Text,
        billing_cycles -> Nullable<Int4>,
        created_at -> Timestamp,
        uses_product_pricing -> Bool,
        tax_inclusive -> Bool,
        credit_exhausted_rule -> Nullable<CreditExhaustedRuleEnum>,
        credit_exhausted_caps -> Jsonb,
    }
}

diesel::table! {
    plan_version_add_on (id) {
        id -> Uuid,
        plan_version_id -> Uuid,
        add_on_id -> Uuid,
        price_id -> Nullable<Uuid>,
        self_serviceable -> Nullable<Bool>,
        max_instances_per_subscription -> Nullable<Int4>,
        tenant_id -> Uuid,
        created_at -> Timestamp,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::AdjustmentKindEnum;

    plan_version_adjustment (plan_version_id, kind) {
        plan_version_id -> Uuid,
        kind -> AdjustmentKindEnum,
        amount_subunit -> Int8,
        includes_all_components -> Bool,
        created_at -> Timestamp,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::AdjustmentKindEnum;

    plan_version_adjustment_component (plan_version_id, kind, product_id) {
        plan_version_id -> Uuid,
        kind -> AdjustmentKindEnum,
        product_id -> Uuid,
    }
}

diesel::table! {
    plan_version_annex_template (plan_version_id, annex_template_id) {
        plan_version_id -> Uuid,
        annex_template_id -> Uuid,
        tenant_id -> Uuid,
        created_at -> Timestamp,
    }
}

diesel::table! {
    plan_version_option (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        plan_version_id -> Uuid,
        name -> Text,
        alias -> Text,
        position -> Int4,
        created_at -> Timestamp,
        hidden -> Bool,
    }
}

diesel::table! {
    plan_version_phase (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        plan_version_id -> Uuid,
        seq -> Int4,
        offset_months -> Int4,
        label -> Nullable<Text>,
        terms -> Jsonb,
        created_at -> Timestamp,
    }
}

diesel::table! {
    plan_version_term (plan_version_id) {
        plan_version_id -> Uuid,
        tenant_id -> Uuid,
        term_months -> Int4,
        auto_renew -> Bool,
        renewal_months -> Int4,
        notice_days -> Int4,
        uplift_percent -> Nullable<Numeric>,
        cancellation -> Text,
        termination_fee_subunit -> Nullable<Int8>,
        termination_fee_percent -> Nullable<Numeric>,
        updated_at -> Timestamp,
    }
}

diesel::table! {
    portal_policy (tenant_id) {
        tenant_id -> Uuid,
        actions -> Jsonb,
        increase_payment -> Text,
        rules -> Jsonb,
        updated_at -> Timestamptz,
        spend_limit_stops -> Bool,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::PortalResourceKindEnum;

    portal_token (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        token_hash -> Text,
        resource_kind -> PortalResourceKindEnum,
        resource_id -> Uuid,
        recipient_email -> Nullable<Text>,
        scopes -> Array<Nullable<Text>>,
        delegated -> Bool,
        created_at -> Timestamptz,
        expires_at -> Nullable<Timestamptz>,
        revoked_at -> Nullable<Timestamptz>,
        last_used_at -> Nullable<Timestamptz>,
        last_recovery_at -> Nullable<Timestamptz>,
        client_claims -> Nullable<Jsonb>,
        return_url -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::BillingPeriodEnum;

    price (id) {
        id -> Uuid,
        product_id -> Uuid,
        cadence -> BillingPeriodEnum,
        currency -> Text,
        pricing -> Jsonb,
        tenant_id -> Uuid,
        created_at -> Timestamp,
        archived_at -> Nullable<Timestamp>,
        catalog -> Bool,
        credit_unit_id -> Nullable<Uuid>,
        credit_unit_rate -> Nullable<Numeric>,
        effective_from -> Nullable<Date>,
        supersedes -> Nullable<Uuid>,
    }
}

diesel::table! {
    price_component (id) {
        id -> Uuid,
        name -> Text,
        legacy_fee -> Nullable<Jsonb>,
        plan_version_id -> Uuid,
        product_id -> Nullable<Uuid>,
        billable_metric_id -> Nullable<Uuid>,
        fee_structure -> Nullable<Jsonb>,
    }
}

diesel::table! {
    pricing_experiment (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        name -> Nullable<Text>,
        plan_ids -> Array<Nullable<Uuid>>,
        plan_version_ids -> Array<Nullable<Uuid>>,
        customer_ids -> Array<Nullable<Uuid>>,
        lookback_months -> Int4,
        sample_size -> Int4,
        shock_percent -> Int4,
        status -> Text,
        cohort_size -> Nullable<Int4>,
        sampled -> Nullable<Int4>,
        processed -> Int4,
        reporting_currency -> Nullable<Text>,
        error -> Nullable<Text>,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        started_at -> Nullable<Timestamptz>,
        completed_at -> Nullable<Timestamptz>,
        run_id -> Nullable<Uuid>,
        locked_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    pricing_experiment_candidate (id) {
        id -> Uuid,
        experiment_id -> Uuid,
        tenant_id -> Uuid,
        plan_version_id -> Uuid,
        position -> Int4,
        name -> Text,
        levers -> Jsonb,
    }
}

diesel::table! {
    pricing_experiment_result (candidate_id, subscription_id) {
        candidate_id -> Uuid,
        subscription_id -> Uuid,
        experiment_id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        currency -> Text,
        exact -> Bool,
        weight -> Numeric,
        status -> Text,
        reason -> Nullable<Text>,
        invoices -> Int4,
        months -> Int4,
        issued_cents -> Nullable<Int8>,
        baseline_cents -> Nullable<Int8>,
        candidate_cents -> Nullable<Int8>,
        baseline_monthly_reporting -> Nullable<Int8>,
        candidate_monthly_reporting -> Nullable<Int8>,
        step_monthly_reporting -> Array<Nullable<Int8>>,
        effective_date -> Nullable<Date>,
        protected -> Bool,
        quantities -> Jsonb,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::FeeTypeEnum;

    product (id) {
        id -> Uuid,
        name -> Text,
        description -> Nullable<Text>,
        created_at -> Timestamp,
        updated_at -> Nullable<Timestamp>,
        archived_at -> Nullable<Timestamp>,
        tenant_id -> Uuid,
        product_family_id -> Uuid,
        fee_type -> Nullable<FeeTypeEnum>,
        fee_structure -> Nullable<Jsonb>,
        catalog -> Bool,
        store_committed_at -> Timestamptz,
        tax_category_id -> Nullable<Uuid>,
        icon -> Nullable<Text>,
        color -> Nullable<Text>,
        code -> Text,
    }
}

diesel::table! {
    product_accounting (product_id, invoicing_entity_id) {
        product_id -> Uuid,
        invoicing_entity_id -> Uuid,
        product_code -> Nullable<Text>,
        ledger_account_code -> Nullable<Text>,
    }
}

diesel::table! {
    product_custom_tax (product_id, invoicing_entity_id, custom_tax_id) {
        product_id -> Uuid,
        invoicing_entity_id -> Uuid,
        custom_tax_id -> Uuid,
    }
}

diesel::table! {
    product_family (id) {
        id -> Uuid,
        name -> Text,
        created_at -> Timestamp,
        updated_at -> Nullable<Timestamp>,
        archived_at -> Nullable<Timestamp>,
        tenant_id -> Uuid,
        code -> Text,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::TaxIdCollectionEnum;
    use super::sql_types::CustomerTypeEnum;

    product_family_journey (product_family_id) {
        product_family_id -> Uuid,
        tenant_id -> Uuid,
        signup_plan_id -> Nullable<Uuid>,
        signup_option -> Nullable<Text>,
        period_switch -> Bool,
        self_serve_downgrade -> Bool,
        updated_at -> Timestamptz,
        get_started -> Text,
        signup_url -> Nullable<Text>,
        checkout_token -> Nullable<Text>,
        checkout_allow_coupon_codes -> Bool,
        checkout_require_billing_address -> Bool,
        checkout_tax_id_collection -> TaxIdCollectionEnum,
        checkout_only_buyer_type -> Nullable<CustomerTypeEnum>,
        checkout_success_url -> Nullable<Text>,
        checkout_cancel_url -> Nullable<Text>,
        page_options -> Nullable<Array<Nullable<Text>>>,
        page_currencies -> Nullable<Array<Nullable<Text>>>,
        cancelled_return_since -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    promo_code_attempt (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        attempted_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::TaxIdCollectionEnum;
    use super::sql_types::CustomerTypeEnum;

    purchase_link (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        plan_id -> Uuid,
        name -> Text,
        token -> Text,
        allow_coupon_codes -> Bool,
        listed -> Bool,
        success_url -> Nullable<Text>,
        cancel_url -> Nullable<Text>,
        require_billing_address -> Bool,
        tax_id_collection -> TaxIdCollectionEnum,
        only_buyer_type -> Nullable<CustomerTypeEnum>,
        created_at -> Timestamp,
        updated_at -> Timestamp,
        archived_at -> Nullable<Timestamp>,
        plan_option -> Nullable<Text>,
        promotion_code -> Nullable<Text>,
        offer_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    purchase_link_session (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        purchase_link_id -> Nullable<Uuid>,
        customer_id -> Uuid,
        checkout_session_id -> Nullable<Uuid>,
        attempt_id -> Text,
        license_instance_id -> Nullable<Text>,
        license_instance_public_key -> Nullable<Text>,
        created_at -> Timestamp,
        cleaned_up_at -> Nullable<Timestamp>,
        product_family_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    purchase_pow_spent (challenge) {
        challenge -> Text,
        expires_at -> Timestamp,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::QuoteStatusEnum;
    use super::sql_types::SubscriptionActivationConditionEnum;
    use super::sql_types::QuoteSignatureLevelEnum;
    use super::sql_types::QuoteApprovalStatusEnum;

    quote (id) {
        id -> Uuid,
        status -> QuoteStatusEnum,
        created_at -> Timestamptz,
        updated_at -> Nullable<Timestamptz>,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        plan_version_id -> Uuid,
        currency -> Varchar,
        quote_number -> Varchar,
        trial_duration_days -> Nullable<Int4>,
        billing_start_date -> Nullable<Date>,
        billing_end_date -> Nullable<Date>,
        billing_day_anchor -> Nullable<Int4>,
        activation_condition -> SubscriptionActivationConditionEnum,
        valid_until -> Nullable<Timestamptz>,
        expires_at -> Nullable<Timestamptz>,
        accepted_at -> Nullable<Timestamptz>,
        declined_at -> Nullable<Timestamptz>,
        internal_notes -> Nullable<Text>,
        cover_image -> Nullable<Uuid>,
        overview -> Nullable<Text>,
        terms_and_services -> Nullable<Text>,
        net_terms -> Int4,
        attachments -> Jsonb,
        pdf_document_id -> Nullable<Uuid>,
        sharing_key -> Nullable<Varchar>,
        converted_to_invoice_id -> Nullable<Uuid>,
        converted_to_subscription_id -> Nullable<Uuid>,
        converted_at -> Nullable<Timestamptz>,
        recipients -> Jsonb,
        purchase_order -> Nullable<Text>,
        auto_advance_invoices -> Bool,
        charge_automatically -> Bool,
        invoice_memo -> Nullable<Text>,
        invoice_threshold -> Nullable<Numeric>,
        create_subscription_on_acceptance -> Bool,
        payment_methods_config -> Nullable<Jsonb>,
        custom_properties -> Jsonb,
        revision -> Int4,
        document_hash -> Nullable<Text>,
        published_at -> Nullable<Timestamptz>,
        first_viewed_at -> Nullable<Timestamptz>,
        owner_id -> Nullable<Uuid>,
        template_id -> Nullable<Uuid>,
        decline_reason -> Nullable<Text>,
        display_options -> Jsonb,
        sections -> Jsonb,
        signature_level -> QuoteSignatureLevelEnum,
        consent_text -> Nullable<Text>,
        countersigners -> Jsonb,
        approval_status -> QuoteApprovalStatusEnum,
        hubspot_deal_id -> Nullable<Text>,
        max_discount_percent -> Nullable<Numeric>,
        changes_requested_at -> Nullable<Timestamptz>,
        allow_questions -> Bool,
        allow_change_requests -> Bool,
        allow_decline -> Bool,
        last_sent_at -> Nullable<Timestamptz>,
        plan_option -> Nullable<Text>,
        resource_id -> Nullable<Uuid>,
        trial_free -> Nullable<Bool>,
        trial_plan_id -> Nullable<Uuid>,
        trial_end_action -> Text,
        store_committed_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::SubscriptionFeeBillingPeriod;

    quote_add_on (id) {
        id -> Uuid,
        name -> Text,
        quote_id -> Uuid,
        add_on_id -> Uuid,
        period -> SubscriptionFeeBillingPeriod,
        legacy_fee -> Nullable<Jsonb>,
        product_id -> Nullable<Uuid>,
        price_id -> Nullable<Uuid>,
        quantity -> Int4,
        description -> Nullable<Text>,
        sort_order -> Int4,
        discount_percent -> Nullable<Numeric>,
        list_fee -> Nullable<Jsonb>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::AdjustmentKindEnum;

    quote_adjustment (quote_id, kind) {
        quote_id -> Uuid,
        kind -> AdjustmentKindEnum,
        amount_subunit -> Int8,
        includes_all_components -> Bool,
        pending_extra_product_names -> Array<Nullable<Text>>,
        created_at -> Timestamp,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::AdjustmentKindEnum;

    quote_adjustment_component (quote_id, kind, product_id) {
        quote_id -> Uuid,
        kind -> AdjustmentKindEnum,
        product_id -> Uuid,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::QuoteApprovalStatusEnum;

    quote_approval (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        quote_id -> Uuid,
        revision -> Int4,
        document_hash -> Text,
        rule_ids -> Array<Nullable<Uuid>>,
        status -> QuoteApprovalStatusEnum,
        requested_by -> Nullable<Uuid>,
        requested_at -> Timestamptz,
        request_note -> Nullable<Text>,
        decided_by -> Nullable<Uuid>,
        decided_at -> Nullable<Timestamptz>,
        decision_note -> Nullable<Text>,
    }
}

diesel::table! {
    quote_approval_rule (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        name -> Text,
        min_discount_percent -> Nullable<Numeric>,
        max_net_terms_days -> Nullable<Int4>,
        max_trial_days -> Nullable<Int4>,
        always -> Bool,
        approver_user_ids -> Array<Nullable<Uuid>>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        archived_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    quote_attachment (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        document_id -> Uuid,
        filename -> Text,
        content_type -> Text,
        size_bytes -> Int8,
        sha256 -> Text,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    quote_comment (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        quote_id -> Uuid,
        revision -> Int4,
        author_user_id -> Nullable<Uuid>,
        author_email -> Nullable<Text>,
        author_name -> Text,
        body -> Text,
        shared -> Bool,
        is_change_request -> Bool,
        resolved_at -> Nullable<Timestamptz>,
        resolved_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
        anchor -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::*;

    quote_contract_value (quote_id) {
        quote_id -> Uuid,
        tenant_id -> Uuid,
        value -> Jsonb,
        computed_at -> Timestamp,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::SubscriptionFeeBillingPeriod;

    quote_component (id) {
        id -> Uuid,
        name -> Text,
        quote_id -> Uuid,
        price_component_id -> Nullable<Uuid>,
        product_id -> Nullable<Uuid>,
        period -> SubscriptionFeeBillingPeriod,
        legacy_fee -> Nullable<Jsonb>,
        is_override -> Bool,
        price_id -> Nullable<Uuid>,
        example_usage_quantity -> Nullable<Numeric>,
        description -> Nullable<Text>,
        sort_order -> Int4,
        discount_percent -> Nullable<Numeric>,
        list_fee -> Nullable<Jsonb>,
    }
}

diesel::table! {
    quote_coupon (id) {
        id -> Uuid,
        quote_id -> Uuid,
        coupon_id -> Uuid,
        offer_snapshot -> Nullable<Jsonb>,
    }
}

diesel::table! {
    quote_draft (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        quote_id -> Nullable<Uuid>,
        created_by -> Uuid,
        updated_by -> Nullable<Uuid>,
        label -> Nullable<Text>,
        payload -> Jsonb,
        payload_version -> Int4,
        version -> Int4,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        customer_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    quote_evidence_event (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        quote_id -> Uuid,
        seq -> Int4,
        kind -> Text,
        actor_email -> Nullable<Text>,
        ip_address -> Nullable<Text>,
        user_agent -> Nullable<Text>,
        revision -> Int4,
        document_hash -> Nullable<Text>,
        details -> Jsonb,
        occurred_at -> Timestamptz,
        prev_hash -> Nullable<Text>,
        hash -> Text,
    }
}

diesel::table! {
    quote_offer (quote_id) {
        quote_id -> Uuid,
        tenant_id -> Uuid,
        offer_id -> Nullable<Uuid>,
        offer_snapshot -> Nullable<Jsonb>,
        created_at -> Timestamptz,
        asked -> Text,
        frozen_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    quote_conversion_failure (quote_id) {
        quote_id -> Uuid,
        tenant_id -> Uuid,
        error -> Text,
        failed_at -> Timestamp,
    }
}

diesel::table! {
    quote_number_sequence (tenant_id) {
        tenant_id -> Uuid,
        last_number -> Int8,
    }
}

diesel::table! {
    quote_milestone (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        quote_id -> Uuid,
        position -> Int4,
        label -> Text,
        amount_subunit -> Int8,
        due -> Text,
        due_date -> Nullable<Date>,
        created_at -> Timestamp,
    }
}

diesel::table! {
    quote_phase (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        quote_id -> Uuid,
        seq -> Int4,
        offset_months -> Int4,
        label -> Nullable<Text>,
        terms -> Jsonb,
        created_at -> Timestamp,
    }
}

diesel::table! {
    quote_portal_access (quote_id) {
        quote_id -> Uuid,
        tenant_id -> Uuid,
        portal_policy_id -> Nullable<Uuid>,
        actions -> Jsonb,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    quote_recipient_engagement (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        quote_id -> Uuid,
        email -> Text,
        view_count -> Int4,
        first_viewed_at -> Timestamptz,
        last_viewed_at -> Timestamptz,
        last_viewed_revision -> Int4,
    }
}

diesel::table! {
    quote_revision (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        quote_id -> Uuid,
        revision -> Int4,
        snapshot -> Jsonb,
        document_hash -> Text,
        created_by -> Nullable<Text>,
        created_at -> Timestamptz,
        superseded_at -> Nullable<Timestamptz>,
        pdf_document_id -> Nullable<Uuid>,
        contract_value -> Nullable<Jsonb>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::QuoteSignerRoleEnum;

    quote_signature (id) {
        id -> Uuid,
        quote_id -> Uuid,
        signed_by_name -> Varchar,
        signed_by_email -> Varchar,
        signed_by_title -> Nullable<Varchar>,
        signature_data -> Nullable<Text>,
        signature_method -> Varchar,
        signed_at -> Timestamptz,
        ip_address -> Nullable<Varchar>,
        user_agent -> Nullable<Text>,
        verification_token -> Nullable<Varchar>,
        verified_at -> Nullable<Timestamptz>,
        signer_role -> QuoteSignerRoleEnum,
        revision -> Nullable<Int4>,
        document_hash -> Nullable<Text>,
        consent_text -> Nullable<Text>,
        otp_verified_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    quote_signature_certificate (quote_id) {
        quote_id -> Uuid,
        tenant_id -> Uuid,
        revision -> Int4,
        document_hash -> Text,
        evidence_hash -> Text,
        pdf_document_id -> Nullable<Uuid>,
        pdf_hash -> Nullable<Text>,
        seal_key_id -> Nullable<Text>,
        seal_signature -> Nullable<Text>,
        timestamp_authority -> Nullable<Text>,
        timestamp_token -> Nullable<Text>,
        created_at -> Timestamptz,
        document_included -> Bool,
    }
}

diesel::table! {
    quote_signature_otp (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        quote_id -> Uuid,
        email -> Text,
        code_hash -> Text,
        attempts -> Int4,
        created_at -> Timestamptz,
        expires_at -> Timestamptz,
        verified_at -> Nullable<Timestamptz>,
        consumed_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    quote_template (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        name -> Text,
        description -> Nullable<Text>,
        payload -> Jsonb,
        expires_after_days -> Nullable<Int4>,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        archived_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    quote_term (quote_id) {
        quote_id -> Uuid,
        tenant_id -> Uuid,
        term_months -> Int4,
        auto_renew -> Bool,
        renewal_months -> Int4,
        notice_days -> Int4,
        uplift_percent -> Nullable<Numeric>,
        updated_at -> Timestamp,
        cancellation -> Text,
        termination_fee_subunit -> Nullable<Int8>,
        termination_fee_percent -> Nullable<Numeric>,
    }
}

diesel::table! {
    quote_view (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        quote_id -> Uuid,
        email -> Text,
        revision -> Int4,
        viewed_at -> Timestamptz,
        last_seen_at -> Timestamptz,
        ip_address -> Nullable<Text>,
        user_agent -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::RateCardUnmatchedEnum;
    use super::sql_types::RateCardPurposeEnum;

    rate_card (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        code -> Text,
        name -> Text,
        metric_id -> Uuid,
        dimensions -> Array<Nullable<Text>>,
        credit_unit_id -> Nullable<Uuid>,
        on_unmatched -> RateCardUnmatchedEnum,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        archived_at -> Nullable<Timestamptz>,
        unit_size -> Numeric,
        purpose -> RateCardPurposeEnum,
    }
}

diesel::table! {
    rate_card_entry (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        rate_card_id -> Uuid,
        key -> Array<Nullable<Text>>,
        effective_from -> Date,
        rate -> Nullable<Numeric>,
        label -> Nullable<Text>,
        created_at -> Timestamptz,
        currency -> Nullable<Text>,
    }
}

diesel::table! {
    rate_card_sync (rate_card_id) {
        rate_card_id -> Uuid,
        tenant_id -> Uuid,
        source -> Text,
        markup -> Numeric,
        currencies -> Jsonb,
        scope -> Array<Nullable<Text>>,
        overrides -> Jsonb,
        paused -> Bool,
        synced_at -> Nullable<Timestamptz>,
        source_version -> Nullable<Text>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        follows_rate_card_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    rate_card_sync_approval (rate_card_id) {
        rate_card_id -> Uuid,
        tenant_id -> Uuid,
        source_rates -> Jsonb,
        source_version -> Text,
        approved_at -> Timestamptz,
        approved_by -> Nullable<Uuid>,
        pending_since -> Nullable<Timestamptz>,
        pending_version -> Nullable<Text>,
    }
}

diesel::table! {
    renewal_settings (tenant_id) {
        tenant_id -> Uuid,
        checkpoints -> Array<Nullable<Int4>>,
        customer_reminder_days -> Nullable<Int4>,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    resource (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        resource_type_id -> Uuid,
        key_value -> Text,
        name -> Nullable<Text>,
        attributes -> Jsonb,
        archived_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    resource_type (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        code -> Text,
        name -> Text,
        plural_name -> Text,
        parent_type_id -> Nullable<Uuid>,
        attributes -> Jsonb,
        archived_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    resource_type_key (resource_type_id, position) {
        tenant_id -> Uuid,
        resource_type_id -> Uuid,
        key -> Text,
        position -> Int4,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::RetentionOfferKindEnum;

    retention_offer (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        kind -> RetentionOfferKindEnum,
        title -> Text,
        description -> Text,
        coupon_id -> Nullable<Uuid>,
        plan_id -> Nullable<Uuid>,
        archived_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        offer_id -> Nullable<Uuid>,
        plan_option -> Nullable<Text>,
    }
}

diesel::table! {
    retention_reason (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        label -> Text,
        position -> Int4,
        offer_id -> Nullable<Uuid>,
        archived_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::RetentionOfferKindEnum;
    use super::sql_types::RetentionOutcomeEnum;

    retention_session (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        subscription_id -> Uuid,
        reason_id -> Nullable<Uuid>,
        reason_label -> Nullable<Text>,
        comment -> Nullable<Text>,
        offer_id -> Nullable<Uuid>,
        offer_kind -> Nullable<RetentionOfferKindEnum>,
        offer_target -> Nullable<Uuid>,
        outcome -> RetentionOutcomeEnum,
        created_at -> Timestamptz,
        resolved_at -> Nullable<Timestamptz>,
        claimed_at -> Nullable<Timestamptz>,
        contact_handled_at -> Nullable<Timestamptz>,
        store_committed_at -> Timestamptz,
    }
}

diesel::table! {
    retention_settings (tenant_id) {
        tenant_id -> Uuid,
        enabled -> Bool,
        offer_cooldown_days -> Int4,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    revrec_contract (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        invoicing_entity_id -> Uuid,
        subscription_id -> Uuid,
        product_id -> Nullable<Uuid>,
        currency -> Text,
        effective_from -> Date,
        term_end -> Date,
        scheduled -> Int8,
        carried -> Int8,
        period -> Date,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    revrec_contract_adjustment (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        invoicing_entity_id -> Uuid,
        subscription_id -> Uuid,
        product_id -> Nullable<Uuid>,
        through -> Date,
        amount -> Int8,
        functional_amount -> Int8,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    revrec_period (invoicing_entity_id, month) {
        invoicing_entity_id -> Uuid,
        tenant_id -> Uuid,
        month -> Date,
        closed_at -> Timestamptz,
        closed_by -> Nullable<Uuid>,
        contract_adjustment -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::RevrecPostingScopeEnum;

    revrec_settings (invoicing_entity_id) {
        invoicing_entity_id -> Uuid,
        tenant_id -> Uuid,
        posting_scope -> Nullable<RevrecPostingScopeEnum>,
        accrue_unbilled_usage -> Bool,
        cutover_date -> Nullable<Date>,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    role (id) {
        id -> Uuid,
        organization_id -> Uuid,
        name -> Text,
        permissions -> Array<Nullable<Text>>,
        is_system -> Bool,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    rollout (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        name -> Text,
        kind -> Text,
        source_plan_id -> Uuid,
        source_version_ids -> Array<Uuid>,
        target_plan_version_id -> Nullable<Uuid>,
        index_percent -> Nullable<Numeric>,
        retire_source -> Bool,
        currencies -> Array<Text>,
        customer_ids -> Array<Uuid>,
        excluded_customer_ids -> Array<Uuid>,
        customer_filter -> Nullable<Jsonb>,
        idempotency_key -> Nullable<Text>,
        settings -> Jsonb,
        origin -> Nullable<Jsonb>,
        status -> Text,
        revision -> Int4,
        scheduled_by -> Nullable<Uuid>,
        scheduled_at -> Nullable<Timestamptz>,
        review_due_on -> Nullable<Date>,
        review_reminded_at -> Nullable<Timestamptz>,
        finished_at -> Nullable<Timestamptz>,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    rollout_event (id) {
        id -> Uuid,
        rollout_id -> Uuid,
        tenant_id -> Uuid,
        subscription_id -> Nullable<Uuid>,
        kind -> Text,
        actor -> Nullable<Uuid>,
        comment -> Nullable<Text>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    rollout_subscription (rollout_id, subscription_id) {
        rollout_id -> Uuid,
        subscription_id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        revision -> Int4,
        status -> Text,
        detail -> Nullable<Text>,
        left_out_by_hand -> Bool,
        segment -> Nullable<Text>,
        segment_reasons -> Array<Text>,
        segment_by_hand -> Bool,
        owner_user_id -> Nullable<Uuid>,
        track -> Nullable<Text>,
        effective_date -> Nullable<Date>,
        ramp_from -> Nullable<Date>,
        notice_on -> Nullable<Date>,
        currency -> Nullable<Text>,
        before_cents -> Nullable<Int8>,
        after_cents -> Nullable<Int8>,
        period_months -> Nullable<Int4>,
        proposal -> Nullable<Jsonb>,
        estimate -> Nullable<Jsonb>,
        review -> Text,
        adjustment -> Nullable<Jsonb>,
        reviewed_by -> Nullable<Uuid>,
        reviewed_at -> Nullable<Timestamptz>,
        review_defaulted -> Bool,
        notify -> Bool,
        claimed_until -> Nullable<Timestamptz>,
        written_at -> Nullable<Timestamptz>,
        applied_at -> Nullable<Timestamptz>,
        notice_sent_at -> Nullable<Timestamptz>,
        retraction_sent_at -> Nullable<Timestamptz>,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::SandboxPoolStatusEnum;

    sandbox_pool_tenant (tenant_id) {
        tenant_id -> Uuid,
        status -> SandboxPoolStatusEnum,
        created_at -> Timestamp,
        ready_at -> Nullable<Timestamp>,
        claimed_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::SandboxSeedStatusEnum;

    sandbox_seed (tenant_id) {
        tenant_id -> Uuid,
        status -> SandboxSeedStatusEnum,
        failure_reason -> Nullable<Text>,
        started_at -> Timestamp,
        finished_at -> Nullable<Timestamp>,
        template -> Nullable<Text>,
        template_version -> Nullable<Int4>,
        claimed_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    segment (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        name -> Text,
        definition -> Jsonb,
        created_at -> Timestamp,
        updated_at -> Nullable<Timestamp>,
        archived_at -> Nullable<Timestamp>,
        tracked -> Bool,
        refreshed_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    segment_member (segment_id, customer_id) {
        segment_id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        entered_at -> Timestamp,
        left_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    sent_email (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        sent_at -> Timestamptz,
        subject -> Text,
        from_addr -> Text,
        reply_to -> Nullable<Text>,
        recipients -> Array<Nullable<Text>>,
        body_html -> Text,
        attachments -> Nullable<Jsonb>,
        kind -> Nullable<Text>,
        locale -> Nullable<Text>,
        invoicing_entity_id -> Nullable<Uuid>,
        context -> Nullable<Jsonb>,
        dedupe_key -> Nullable<Text>,
        resent_from -> Nullable<Uuid>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::SlotTransactionStatus;

    slot_transaction (id) {
        id -> Uuid,
        subscription_id -> Uuid,
        delta -> Int4,
        prev_active_slots -> Int4,
        effective_at -> Timestamp,
        transaction_at -> Timestamp,
        #[max_length = 255]
        unit -> Varchar,
        status -> SlotTransactionStatus,
        invoice_id -> Nullable<Uuid>,
        managed_quantity_id -> Uuid,
        removal_waits_for_renewal -> Bool,
        store_committed_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::SpendLimitActionEnum;
    use super::sql_types::SpendLimitSetByEnum;

    spend_limit (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        currency -> Text,
        amount_minor -> Int8,
        thresholds -> Array<Nullable<Int4>>,
        action -> SpendLimitActionEnum,
        set_by -> SpendLimitSetByEnum,
        version -> Int4,
        archived_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        notify_customer -> Bool,
    }
}

diesel::table! {
    sql_api_key (api_token_id) {
        api_token_id -> Uuid,
        tenant_id -> Uuid,
        created_at -> Timestamp,
        saved_queries_only -> Bool,
    }
}

diesel::table! {
    sql_query_run (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        saved_query_id -> Nullable<Uuid>,
        user_id -> Nullable<Uuid>,
        api_token_id -> Nullable<Uuid>,
        sql -> Text,
        succeeded -> Bool,
        error -> Nullable<Text>,
        row_count -> Nullable<Int4>,
        elapsed_ms -> Nullable<Int8>,
        rows_read -> Nullable<Int8>,
        bytes_read -> Nullable<Int8>,
        finished_at -> Nullable<Timestamp>,
        charged -> Bool,
        truncated -> Bool,
        result_stored -> Bool,
        created_at -> Timestamp,
        schedule_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    sql_query_schedule (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        saved_query_id -> Uuid,
        frequency -> Text,
        hour_utc -> Int2,
        day -> Nullable<Int2>,
        recipients -> Array<Text>,
        enabled -> Bool,
        next_run_at -> Timestamp,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamp,
        updated_at -> Timestamp,
        channel_ids -> Array<Uuid>,
        only_if_rows -> Bool,
    }
}

diesel::table! {
    sql_saved_query (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        name -> Text,
        description -> Nullable<Text>,
        sql -> Text,
        visualization -> Jsonb,
        parameters -> Jsonb,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamp,
        updated_at -> Timestamp,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::StoredObjectKindEnum;

    stored_object (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        kind -> StoredObjectKindEnum,
        key -> Text,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::BillingPeriodEnum;
    use super::sql_types::SubscriptionActivationConditionEnum;
    use super::sql_types::SubscriptionStatusEnum;

    subscription (id) {
        id -> Uuid,
        customer_id -> Uuid,
        billing_day_anchor -> Int2,
        tenant_id -> Uuid,
        start_date -> Date,
        plan_version_id -> Uuid,
        created_at -> Timestamp,
        net_terms -> Int4,
        invoice_memo -> Nullable<Text>,
        invoice_threshold -> Nullable<Numeric>,
        activated_at -> Nullable<Timestamp>,
        #[max_length = 3]
        currency -> Varchar,
        mrr_cents -> Int8,
        period -> BillingPeriodEnum,
        pending_checkout -> Bool,
        end_date -> Nullable<Date>,
        activation_condition -> SubscriptionActivationConditionEnum,
        billing_start_date -> Nullable<Date>,
        conn_meta -> Nullable<Jsonb>,
        status -> SubscriptionStatusEnum,
        current_period_start -> Date,
        current_period_end -> Nullable<Date>,
        auto_advance_invoices -> Bool,
        charge_automatically -> Bool,
        purchase_order -> Nullable<Text>,
        quote_id -> Nullable<Uuid>,
        backdate_invoices -> Bool,
        payment_methods_config -> Nullable<Jsonb>,
        imported_at -> Nullable<Timestamp>,
        custom_properties -> Jsonb,
        terminated_at -> Nullable<Timestamp>,
        tax_inclusive -> Bool,
        tax_inclusive_rate -> Nullable<Numeric>,
        usage_filter_property -> Nullable<Text>,
        usage_filter_value -> Nullable<Text>,
        usage_filter_since -> Nullable<Timestamp>,
        lifecycle_suspended -> Bool,
        reconcile_from -> Nullable<Date>,
        next_wake_at -> Nullable<Timestamptz>,
        reconcile_arrears_from -> Nullable<Date>,
        billing_failures -> Int4,
        billing_first_failed_at -> Nullable<Timestamptz>,
        billing_last_failed_at -> Nullable<Timestamptz>,
        billing_last_error -> Nullable<Text>,
        billing_retry_at -> Nullable<Timestamptz>,
        plan_option_id -> Nullable<Uuid>,
        external_id -> Nullable<Text>,
        updated_at -> Nullable<Timestamptz>,
        resource_id -> Nullable<Uuid>,
        sold_via -> Nullable<Text>,
        store_committed_at -> Timestamptz,
        currency_provisional -> Bool,
        usage_from -> Nullable<Timestamp>,
    }
}

diesel::table! {
    subscription_activity (subscription_id) {
        subscription_id -> Uuid,
        tenant_id -> Uuid,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::SubscriptionFeeBillingPeriod;

    subscription_add_on (id) {
        id -> Uuid,
        name -> Text,
        subscription_id -> Uuid,
        add_on_id -> Uuid,
        period -> SubscriptionFeeBillingPeriod,
        legacy_fee -> Nullable<Jsonb>,
        created_at -> Timestamp,
        product_id -> Nullable<Uuid>,
        price_id -> Nullable<Uuid>,
        quantity -> Int4,
        effective_from -> Date,
        effective_to -> Nullable<Date>,
        lineage_id -> Nullable<Uuid>,
        added_by_amendment -> Bool,
        usage_from -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::AdjustmentKindEnum;

    subscription_adjustment (subscription_id, kind, effective_from) {
        subscription_id -> Uuid,
        kind -> AdjustmentKindEnum,
        amount_subunit -> Int8,
        includes_all_components -> Bool,
        is_override -> Bool,
        created_at -> Timestamp,
        effective_from -> Date,
        effective_to -> Nullable<Date>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::AdjustmentKindEnum;

    subscription_adjustment_component (subscription_id, kind, effective_from, product_id) {
        subscription_id -> Uuid,
        kind -> AdjustmentKindEnum,
        product_id -> Uuid,
        effective_from -> Date,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::SubscriptionChangeKindEnum;
    use super::sql_types::ActorTypeEnum;

    subscription_change (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        subscription_id -> Uuid,
        kind -> SubscriptionChangeKindEnum,
        effective_at -> Timestamp,
        change -> Jsonb,
        written_facts -> Nullable<Jsonb>,
        withdrawn_at -> Nullable<Timestamp>,
        withdrawn_reason -> Nullable<Text>,
        source -> Text,
        created_by_customer -> Bool,
        actor_type -> ActorTypeEnum,
        actor_uuid -> Nullable<Uuid>,
        actor_alias -> Nullable<Text>,
        created_at -> Timestamp,
        updated_at -> Timestamp,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::SubscriptionFeeBillingPeriod;

    subscription_component (id) {
        id -> Uuid,
        name -> Text,
        subscription_id -> Uuid,
        price_component_id -> Nullable<Uuid>,
        product_id -> Nullable<Uuid>,
        period -> SubscriptionFeeBillingPeriod,
        legacy_fee -> Nullable<Jsonb>,
        price_id -> Nullable<Uuid>,
        effective_from -> Date,
        effective_to -> Nullable<Date>,
        lineage_id -> Nullable<Uuid>,
        added_by_amendment -> Bool,
        usage_from -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::ActorTypeEnum;

    subscription_ending (subscription_id, kind) {
        subscription_id -> Uuid,
        tenant_id -> Uuid,
        kind -> Text,
        at -> Timestamp,
        reason -> Nullable<Text>,
        actor_type -> ActorTypeEnum,
        actor_uuid -> Nullable<Uuid>,
        actor_alias -> Nullable<Text>,
        created_at -> Timestamp,
        requested_at -> Timestamp,
        id -> Uuid,
        keeps_advance -> Bool,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::SubscriptionEventType;

    subscription_event (id) {
        id -> Uuid,
        mrr_delta -> Nullable<Int8>,
        event_type -> SubscriptionEventType,
        created_at -> Timestamp,
        applies_to -> Date,
        subscription_id -> Uuid,
        bi_mrr_movement_log_id -> Nullable<Uuid>,
        details -> Nullable<Jsonb>,
        outgoing_checked_at -> Nullable<Timestamp>,
        outgoing_next_check_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    subscription_excluded_component (subscription_id, price_component_id) {
        subscription_id -> Uuid,
        price_component_id -> Uuid,
    }
}

diesel::table! {
    subscription_milestone (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        subscription_id -> Uuid,
        quote_milestone_id -> Nullable<Uuid>,
        position -> Int4,
        label -> Text,
        amount_subunit -> Int8,
        due -> Text,
        due_date -> Nullable<Date>,
        component_id -> Nullable<Uuid>,
        on_ending -> Bool,
        billed_at -> Nullable<Timestamp>,
        waived_at -> Nullable<Timestamp>,
        waived_reason -> Nullable<Text>,
        created_at -> Timestamp,
    }
}

diesel::table! {
    subscription_phase (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        subscription_id -> Uuid,
        seq -> Int4,
        start_date -> Date,
        label -> Nullable<Text>,
        terms -> Jsonb,
        change_id -> Uuid,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamp,
        withdrawn_at -> Nullable<Timestamp>,
        rollout_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::BillingPeriodEnum;

    subscription_plan_window (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        subscription_id -> Uuid,
        plan_version_id -> Uuid,
        from_date -> Date,
        to_date -> Nullable<Date>,
        cadence -> BillingPeriodEnum,
        cadence_origin -> Date,
        created_at -> Timestamp,
    }
}

diesel::table! {
    subscription_plan_window_origin_pending (window_id) {
        window_id -> Uuid,
    }
}

diesel::table! {
    subscription_portal_access (subscription_id) {
        subscription_id -> Uuid,
        tenant_id -> Uuid,
        portal_policy_id -> Nullable<Uuid>,
        actions -> Jsonb,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    subscription_renewal_notice (subscription_id, renewal_date, mode, audience, days_before) {
        subscription_id -> Uuid,
        tenant_id -> Uuid,
        renewal_date -> Date,
        days_before -> Int4,
        mode -> Text,
        notified_at -> Timestamptz,
        audience -> Text,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::SubscriptionChangeKindEnum;

    subscription_settlement_due (subscription_id, effective_on) {
        subscription_id -> Uuid,
        effective_on -> Date,
        tenant_id -> Uuid,
        kind -> SubscriptionChangeKindEnum,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    subscription_start_settled (subscription_id) {
        subscription_id -> Uuid,
        tenant_id -> Uuid,
        at -> Timestamp,
        settled_by -> Text,
        created_at -> Timestamp,
    }
}

diesel::table! {
    subscription_term (subscription_id) {
        subscription_id -> Uuid,
        tenant_id -> Uuid,
        term_end -> Date,
        auto_renew -> Bool,
        renewal_months -> Int4,
        uplift_percent -> Nullable<Numeric>,
        notice_days -> Int4,
        renewal_phase_id -> Nullable<Uuid>,
        created_by -> Nullable<Uuid>,
        updated_at -> Timestamp,
        cancellation -> Text,
        termination_fee_subunit -> Nullable<Int8>,
        termination_fee_percent -> Nullable<Numeric>,
        renewal_terms -> Nullable<Jsonb>,
        renewal_rollout_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    subscription_timeline_item (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        subscription_id -> Uuid,
        kind -> Text,
        add_on_id -> Nullable<Uuid>,
        lineage_id -> Uuid,
        start_date -> Date,
        until_date -> Date,
        terms -> Jsonb,
        label -> Nullable<Text>,
        reason -> Nullable<Text>,
        start_change_id -> Nullable<Uuid>,
        end_change_id -> Uuid,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamp,
        withdrawn_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    subscription_trial (subscription_id) {
        subscription_id -> Uuid,
        tenant_id -> Uuid,
        from_date -> Date,
        until_date -> Date,
        free -> Bool,
        created_at -> Timestamp,
        trial_plan_id -> Nullable<Uuid>,
        trial_offer_id -> Nullable<Uuid>,
        end_action -> Text,
        outcome -> Nullable<Text>,
        ended_at -> Nullable<Timestamp>,
        without_card -> Text,
        without_card_plan_version_id -> Nullable<Uuid>,
        without_card_option -> Nullable<Text>,
    }
}

diesel::table! {
    subscription_trial_notice (subscription_id, trial_end) {
        subscription_id -> Uuid,
        trial_end -> Date,
        tenant_id -> Uuid,
        noticed_at -> Timestamptz,
    }
}

diesel::table! {
    subscription_usage_filter (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        subscription_id -> Uuid,
        property -> Nullable<Text>,
        value -> Nullable<Text>,
        effective_from -> Timestamp,
        effective_until -> Nullable<Timestamp>,
        created_at -> Timestamp,
    }
}

diesel::table! {
    tax_category (id) {
        id -> Uuid,
        tenant_id -> Nullable<Uuid>,
        parent_id -> Nullable<Uuid>,
        key -> Text,
        name -> Text,
        is_builtin -> Bool,
        created_at -> Timestamp,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::TenantEnvironmentEnum;
    use super::sql_types::TenantStatusEnum;
    use super::sql_types::EmailDeliveryModeEnum;

    tenant (id) {
        id -> Uuid,
        name -> Text,
        slug -> Text,
        created_at -> Timestamp,
        updated_at -> Nullable<Timestamp>,
        archived_at -> Nullable<Timestamp>,
        organization_id -> Uuid,
        reporting_currency -> Text,
        environment -> TenantEnvironmentEnum,
        available_currencies -> Array<Nullable<Text>>,
        disable_emails -> Bool,
        last_active_at -> Nullable<Timestamp>,
        status -> TenantStatusEnum,
        alert_evaluation_interval_secs -> Nullable<Int4>,
        email_delivery_mode -> EmailDeliveryModeEnum,
        email_test_recipients -> Array<Nullable<Text>>,
        keep_last_events -> Bool,
        portal_embed_origins -> Array<Nullable<Text>>,
        max_resources_per_customer_type -> Int4,
        entitlement_op_retention_days -> Int4,
        entitlement_op_log_complete_from -> Nullable<Timestamptz>,
        legacy_invoices_production -> Bool,
        documents_as_production -> Bool,
        status_before_deletion -> Nullable<TenantStatusEnum>,
    }
}

diesel::table! {
    trial_offer (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        name -> Text,
        code -> Text,
        duration_days -> Nullable<Int4>,
        free -> Bool,
        trial_plan_id -> Nullable<Uuid>,
        end_action -> Text,
        fallback_plan_version_id -> Nullable<Uuid>,
        eligibility_scope -> Text,
        archived_at -> Nullable<Timestamp>,
        created_at -> Timestamp,
        updated_at -> Timestamp,
        card_required -> Bool,
        without_card -> Text,
        without_card_plan_version_id -> Nullable<Uuid>,
        standalone -> Bool,
        description -> Nullable<Text>,
        fallback_option -> Nullable<Text>,
        without_card_option -> Nullable<Text>,
    }
}

diesel::table! {
    trial_redemption (subscription_id) {
        subscription_id -> Uuid,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        trial_offer_id -> Nullable<Uuid>,
        plan_id -> Uuid,
        product_family_id -> Uuid,
        created_at -> Timestamp,
    }
}

diesel::table! {
    tenant_module (tenant_id, module) {
        tenant_id -> Uuid,
        module -> Text,
        enabled_at -> Timestamptz,
    }
}

diesel::table! {
    usage_alert_state (monitor_id, window_key, level) {
        monitor_id -> Uuid,
        window_key -> Text,
        level -> Int4,
        tenant_id -> Uuid,
        fired_at -> Timestamptz,
        generation -> Int4,
        rearmed -> Bool,
        window_start -> Nullable<Timestamptz>,
        window_end -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    usage_fold (customer_id, billable_metric_id, window_start, grouping, group_key) {
        customer_id -> Uuid,
        billable_metric_id -> Uuid,
        group_key -> Text,
        tenant_id -> Uuid,
        fold_at -> Timestamptz,
        quantity -> Numeric,
        updated_at -> Timestamptz,
        metric_version -> Int8,
        rebuilt_at -> Timestamptz,
        grouping -> Text,
        window_start -> Timestamptz,
    }
}

diesel::table! {
    usage_monitor_state (monitor_id, window_start, group_key) {
        monitor_id -> Uuid,
        window_start -> Timestamptz,
        group_key -> Text,
        tenant_id -> Uuid,
        customer_id -> Uuid,
        monitor_kind -> Text,
        window_end -> Timestamptz,
        used -> Numeric,
        limit_value -> Nullable<Numeric>,
        usage_as_of -> Timestamptz,
        computed_at -> Timestamptz,
        metric_ids -> Nullable<Array<Nullable<Uuid>>>,
    }
}

diesel::table! {
    user (id) {
        id -> Uuid,
        email -> Text,
        created_at -> Timestamp,
        archived_at -> Nullable<Timestamp>,
        password_hash -> Nullable<Text>,
        onboarded -> Bool,
        first_name -> Nullable<Text>,
        last_name -> Nullable<Text>,
        department -> Nullable<Text>,
        totp_secret -> Nullable<Text>,
        totp_enabled -> Bool,
        totp_recovery_codes -> Array<Nullable<Text>>,
        totp_enrolled_at -> Nullable<Timestamp>,
        preferences -> Jsonb,
        session_epoch -> Int4,
    }
}

diesel::table! {
    user_passkey (id) {
        id -> Uuid,
        user_id -> Uuid,
        name -> Text,
        credential_id -> Bytea,
        credential -> Jsonb,
        created_at -> Timestamptz,
        last_used_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::BillingPeriodEnum;

    volume_agreement (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        name -> Text,
        currency -> Text,
        cadence -> BillingPeriodEnum,
        billing_day_anchor -> Int2,
        start_date -> Date,
        end_date -> Nullable<Date>,
        owner_customer_id -> Nullable<Uuid>,
        archived_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
        created_by -> Uuid,
        updated_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    volume_agreement_basis (agreement_id, billable_metric_id, period_start) {
        tenant_id -> Uuid,
        agreement_id -> Uuid,
        billable_metric_id -> Uuid,
        period_start -> Date,
        period_end -> Date,
        quantity -> Numeric,
        closed_at -> Timestamptz,
    }
}

diesel::table! {
    volume_agreement_invoice_basis (invoice_id, billable_metric_id, period_start) {
        tenant_id -> Uuid,
        invoice_id -> Uuid,
        agreement_id -> Uuid,
        billable_metric_id -> Uuid,
        period_start -> Date,
        period_end -> Date,
        quantity -> Numeric,
        recorded_at -> Timestamptz,
    }
}

diesel::table! {
    volume_agreement_member (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        agreement_id -> Uuid,
        subscription_id -> Uuid,
        from_date -> Date,
        until_date -> Nullable<Date>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    volume_agreement_metric (agreement_id, billable_metric_id) {
        agreement_id -> Uuid,
        tenant_id -> Uuid,
        billable_metric_id -> Uuid,
    }
}

diesel::table! {
    volume_agreement_quote (quote_id) {
        quote_id -> Uuid,
        tenant_id -> Uuid,
        agreement_id -> Uuid,
    }
}

diesel::table! {
    webauthn_challenge (id) {
        id -> Uuid,
        user_id -> Nullable<Uuid>,
        kind -> Text,
        state -> Jsonb,
        expires_at -> Timestamptz,
    }
}

diesel::table! {
    webhook_in_event (id) {
        id -> Uuid,
        received_at -> Timestamptz,
        action -> Nullable<Text>,
        key -> Text,
        attempts -> Int4,
        error -> Nullable<Text>,
        provider_config_id -> Uuid,
        event_id -> Nullable<Text>,
        processed_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    webhook_out_attempt (id) {
        id -> Uuid,
        delivery_id -> Uuid,
        attempt_number -> Int4,
        attempted_at -> Timestamp,
        duration_ms -> Int4,
        response_status -> Nullable<Int2>,
        response_body -> Nullable<Text>,
        error -> Nullable<Text>,
        succeeded -> Bool,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::WebhookDeliveryStatusEnum;

    webhook_out_delivery (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        message_id -> Uuid,
        endpoint_id -> Uuid,
        status -> WebhookDeliveryStatusEnum,
        attempt_count -> Int4,
        next_attempt_at -> Nullable<Timestamp>,
        lease_expires_at -> Nullable<Timestamp>,
        last_response_status -> Nullable<Int2>,
        last_error -> Nullable<Text>,
        manual -> Bool,
        created_at -> Timestamp,
        updated_at -> Nullable<Timestamp>,
        completed_at -> Nullable<Timestamp>,
        claimed_at -> Nullable<Timestamp>,
        api_version -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::WebhookEndpointDisabledReasonEnum;

    webhook_out_endpoint (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        url -> Text,
        description -> Nullable<Text>,
        event_types -> Array<Nullable<Text>>,
        secret -> Text,
        previous_secret -> Nullable<Text>,
        previous_secret_expires_at -> Nullable<Timestamp>,
        disabled -> Bool,
        disabled_reason -> Nullable<WebhookEndpointDisabledReasonEnum>,
        disabled_at -> Nullable<Timestamp>,
        consecutive_failures -> Int4,
        last_success_at -> Nullable<Timestamp>,
        last_failure_at -> Nullable<Timestamp>,
        created_at -> Timestamp,
        updated_at -> Nullable<Timestamp>,
        archived_at -> Nullable<Timestamp>,
        max_in_flight -> Int4,
        headers -> Jsonb,
        sensitive_header_values -> Nullable<Text>,
        failing_since -> Nullable<Timestamp>,
        unreachable_streak -> Int4,
        paused_until -> Nullable<Timestamp>,
        rate_limit_per_sec -> Nullable<Int4>,
        legacy_svix_headers -> Bool,
        api_version -> Nullable<Text>,
    }
}

diesel::table! {
    webhook_out_message (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        event_type -> Text,
        payload -> Jsonb,
        created_at -> Timestamp,
    }
}

diesel::table! {
    webhook_out_message_version (message_id, api_version) {
        message_id -> Uuid,
        api_version -> Text,
        payload -> Jsonb,
    }
}

diesel::table! {
    webhook_out_retired_secret (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        endpoint_id -> Uuid,
        secret -> Text,
        expires_at -> Timestamp,
        created_at -> Timestamp,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::WorkflowTriggerTypeEnum;

    workflow (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        name -> Text,
        description -> Nullable<Text>,
        draft -> Jsonb,
        active_version_id -> Nullable<Uuid>,
        trigger_type -> Nullable<WorkflowTriggerTypeEnum>,
        trigger_event -> Nullable<Text>,
        next_fire_at -> Nullable<Timestamptz>,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        archived_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::WorkflowTriggerTypeEnum;
    use super::sql_types::WorkflowRunStatusEnum;

    workflow_run (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        workflow_id -> Uuid,
        version_id -> Uuid,
        trigger_type -> WorkflowTriggerTypeEnum,
        trigger_event_id -> Nullable<Uuid>,
        idempotency_key -> Nullable<Text>,
        status -> WorkflowRunStatusEnum,
        position -> Jsonb,
        context -> Jsonb,
        origin -> Jsonb,
        next_wake_at -> Nullable<Timestamptz>,
        locked_until -> Nullable<Timestamptz>,
        error_code -> Nullable<Text>,
        error_message -> Nullable<Text>,
        failed_node_id -> Nullable<Text>,
        created_by -> Nullable<Uuid>,
        started_at -> Timestamptz,
        updated_at -> Timestamptz,
        finished_at -> Nullable<Timestamptz>,
        customer_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::WorkflowStepStatusEnum;

    workflow_step_run (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        run_id -> Uuid,
        node_id -> Text,
        iteration -> Text,
        kind -> Text,
        status -> WorkflowStepStatusEnum,
        attempts -> Int4,
        input -> Nullable<Jsonb>,
        output -> Nullable<Jsonb>,
        error_code -> Nullable<Text>,
        error_message -> Nullable<Text>,
        request_id -> Nullable<Text>,
        started_at -> Timestamptz,
        finished_at -> Nullable<Timestamptz>,
        subject -> Nullable<Text>,
        money_object -> Nullable<Text>,
    }
}

diesel::table! {
    workflow_event_sample (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        event_type -> Text,
        envelope -> Jsonb,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    workflow_usage (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        workflow_id -> Uuid,
        run_id -> Uuid,
        steps -> Int4,
        recorded_at -> Timestamptz,
    }
}

diesel::table! {
    workflow_version (id) {
        id -> Uuid,
        tenant_id -> Uuid,
        workflow_id -> Uuid,
        version -> Int4,
        definition -> Jsonb,
        api_version -> Text,
        note -> Nullable<Text>,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
    }
}

diesel::joinable!(activation_definition -> tenant (tenant_id));
diesel::joinable!(activation_definition -> user (updated_by));
diesel::joinable!(add_on -> price (price_id));
diesel::joinable!(add_on -> product (product_id));
diesel::joinable!(add_on -> tenant (tenant_id));
diesel::joinable!(add_on_price -> add_on (add_on_id));
diesel::joinable!(add_on_price -> price (price_id));
diesel::joinable!(alert_definition -> tenant (tenant_id));
diesel::joinable!(alert_definition -> user (owner_user_id));
diesel::joinable!(alert_event -> alert_definition (alert_definition_id));
diesel::joinable!(alert_event -> customer (customer_id));
diesel::joinable!(alert_event -> tenant (tenant_id));
diesel::joinable!(alert_segment_member -> alert_definition (alert_definition_id));
diesel::joinable!(alert_segment_member -> customer (customer_id));
diesel::joinable!(alert_segment_member -> tenant (tenant_id));
diesel::joinable!(analytics_dashboard_share -> analytics_saved_view (saved_view_id));
diesel::joinable!(analytics_dashboard_share -> tenant (tenant_id));
diesel::joinable!(analytics_tombstone -> tenant (tenant_id));
diesel::joinable!(analytics_projection_quarantine -> tenant (tenant_id));
diesel::joinable!(analytics_saved_view -> tenant (tenant_id));
diesel::joinable!(api_idempotency_key -> tenant (tenant_id));
diesel::joinable!(api_token -> tenant (tenant_id));
diesel::joinable!(applied_coupon -> coupon (coupon_id));
diesel::joinable!(applied_coupon -> customer (customer_id));
diesel::joinable!(applied_coupon -> subscription (subscription_id));
diesel::joinable!(bank_account -> tenant (tenant_id));
diesel::joinable!(batch_job -> tenant (tenant_id));
diesel::joinable!(batch_job_chunk -> batch_job (job_id));
diesel::joinable!(batch_job_chunk -> tenant (tenant_id));
diesel::joinable!(batch_job_entity -> batch_job (batch_job_id));
diesel::joinable!(batch_job_entity -> tenant (tenant_id));
diesel::joinable!(batch_job_item_failure -> batch_job (job_id));
diesel::joinable!(batch_job_item_failure -> batch_job_chunk (chunk_id));
diesel::joinable!(batch_job_item_failure -> tenant (tenant_id));
diesel::joinable!(bi_mrr_movement_log -> credit_note (credit_note_id));
diesel::joinable!(bi_mrr_movement_log -> customer (customer_id));
diesel::joinable!(bi_mrr_movement_log -> invoice (invoice_id));
diesel::joinable!(bi_mrr_movement_log -> plan_version (plan_version_id));
diesel::joinable!(bi_mrr_movement_log -> subscription (subscription_id));
diesel::joinable!(bi_mrr_movement_log -> tenant (tenant_id));
diesel::joinable!(billable_metric -> product (product_id));
diesel::joinable!(billable_metric -> product_family (product_family_id));
diesel::joinable!(billable_metric -> resource_type (attributed_to_type_id));
diesel::joinable!(billable_metric -> tenant (tenant_id));
diesel::joinable!(billing_controller -> customer (customer_id));
diesel::joinable!(billing_controller -> tenant (tenant_id));
diesel::joinable!(checkout_session -> customer (customer_id));
diesel::joinable!(checkout_session -> plan_version (plan_version_id));
diesel::joinable!(checkout_session -> subscription (subscription_id));
diesel::joinable!(checkout_session -> tenant (tenant_id));
diesel::joinable!(checkout_session -> trial_offer (trial_offer_id));
diesel::joinable!(connect_access_token -> connect_oauth_app (oauth_app_id));
diesel::joinable!(connect_access_token -> organization (connected_organization_id));
diesel::joinable!(connect_authorization_code -> connect_oauth_app (oauth_app_id));
diesel::joinable!(connect_authorization_code -> organization (connected_organization_id));
diesel::joinable!(connect_connected_account -> tenant (connected_tenant_id));
diesel::joinable!(connect_oauth_app -> organization (organization_id));
diesel::joinable!(connect_onboarding_link -> connect_connected_account (connected_account_id));
diesel::joinable!(connect_platform_settings -> invoicing_entity (branding_invoicing_entity_id));
diesel::joinable!(connect_platform_settings -> organization (organization_id));
diesel::joinable!(connect_refresh_token -> connect_access_token (access_token_id));
diesel::joinable!(connector -> tenant (tenant_id));
diesel::joinable!(connector_sync_issue -> connector (connector_id));
diesel::joinable!(connector_sync_issue -> tenant (tenant_id));
diesel::joinable!(cost_category -> tenant (tenant_id));
diesel::joinable!(coupon -> tenant (tenant_id));
diesel::joinable!(coupon -> trial_offer (offer_id));
diesel::joinable!(coupon_add_on -> add_on (add_on_id));
diesel::joinable!(coupon_add_on -> coupon (coupon_id));
diesel::joinable!(coupon_plan -> coupon (coupon_id));
diesel::joinable!(coupon_plan -> plan (plan_id));
diesel::joinable!(credit_balance_projection -> tenant (tenant_id));
diesel::joinable!(credit_customer_inputs -> customer (customer_id));
diesel::joinable!(credit_customer_inputs -> tenant (tenant_id));
diesel::joinable!(credit_note -> customer (customer_id));
diesel::joinable!(credit_note -> invoice (invoice_id));
diesel::joinable!(credit_note -> invoicing_entity (invoicing_entity_id));
diesel::joinable!(credit_note -> plan_version (plan_version_id));
diesel::joinable!(credit_note -> subscription (subscription_id));
diesel::joinable!(credit_note -> tenant (tenant_id));
diesel::joinable!(credit_recompute_mark -> customer (customer_id));
diesel::joinable!(credit_recompute_mark -> tenant (tenant_id));
diesel::joinable!(credit_tenant_inputs -> tenant (tenant_id));
diesel::joinable!(credit_unit -> product (product_id));
diesel::joinable!(credit_unit -> tenant (tenant_id));
diesel::joinable!(credit_unit_price -> tenant (tenant_id));
diesel::joinable!(credit_usage_settlement -> customer (customer_id));
diesel::joinable!(credit_usage_settlement -> invoice (invoice_id));
diesel::joinable!(credit_usage_settlement -> subscription (subscription_id));
diesel::joinable!(credit_usage_settlement -> tenant (tenant_id));
diesel::joinable!(custom_property_definition -> tenant (tenant_id));
diesel::joinable!(custom_tax -> invoicing_entity (invoicing_entity_id));
diesel::joinable!(custom_tax -> tax_category (tax_category_id));
diesel::joinable!(custom_tax -> tenant (tenant_id));
diesel::joinable!(customer -> invoicing_entity (invoicing_entity_id));
diesel::joinable!(customer -> payment_reminder_sequence (payment_reminder_sequence_id));
diesel::joinable!(customer -> tenant (tenant_id));
diesel::joinable!(customer -> user (owner_user_id));
diesel::joinable!(customer_acquisition -> customer (customer_id));
diesel::joinable!(customer_acquisition -> tenant (tenant_id));
diesel::joinable!(customer_activation_refresh -> tenant (tenant_id));
diesel::joinable!(customer_activation_state -> customer (customer_id));
diesel::joinable!(customer_activation_state -> plan (plan_id));
diesel::joinable!(customer_activation_state -> tenant (tenant_id));
diesel::joinable!(customer_balance_pending_tx -> customer (customer_id));
diesel::joinable!(customer_balance_pending_tx -> customer_balance_tx (tx_id));
diesel::joinable!(customer_balance_pending_tx -> invoice (invoice_id));
diesel::joinable!(customer_balance_pending_tx -> tenant (tenant_id));
diesel::joinable!(customer_balance_pending_tx -> user (created_by));
diesel::joinable!(customer_balance_tx -> customer (customer_id));
diesel::joinable!(customer_balance_tx -> invoice (invoice_id));
diesel::joinable!(customer_balance_tx -> tenant (tenant_id));
diesel::joinable!(customer_balance_tx -> user (created_by));
diesel::joinable!(customer_connection -> connector (connector_id));
diesel::joinable!(customer_connection -> customer (customer_id));
diesel::joinable!(customer_credit_account -> customer (customer_id));
diesel::joinable!(customer_credit_account -> tenant (tenant_id));
diesel::joinable!(customer_credit_auto_top_up -> credit_unit_price (agreed_price_id));
diesel::joinable!(customer_credit_auto_top_up -> customer_payment_method (payment_method_id));
diesel::joinable!(customer_credit_auto_top_up -> tenant (tenant_id));
diesel::joinable!(customer_credit_entry -> customer_credit_grant (grant_id));
diesel::joinable!(customer_credit_entry -> tenant (tenant_id));
diesel::joinable!(customer_credit_grant -> customer (customer_id));
diesel::joinable!(customer_credit_grant -> subscription (subscription_id));
diesel::joinable!(customer_credit_grant -> tenant (tenant_id));
diesel::joinable!(customer_credit_grant_product -> customer_credit_grant (grant_id));
diesel::joinable!(customer_credit_grant_product -> product (product_id));
diesel::joinable!(customer_credit_grant_product -> tenant (tenant_id));
diesel::joinable!(customer_credit_line_allocation -> customer_credit_grant (grant_id));
diesel::joinable!(customer_credit_line_allocation -> tenant (tenant_id));
diesel::joinable!(customer_credit_operation -> customer (customer_id));
diesel::joinable!(customer_credit_operation -> invoice (invoice_id));
diesel::joinable!(customer_credit_operation -> payment_transaction (payment_transaction_id));
diesel::joinable!(customer_credit_operation -> tenant (tenant_id));
diesel::joinable!(customer_credit_purchase -> customer (customer_id));
diesel::joinable!(customer_credit_purchase -> invoice (invoice_id));
diesel::joinable!(customer_credit_purchase -> tenant (tenant_id));
diesel::joinable!(customer_credit_unrecovered -> tenant (tenant_id));
diesel::joinable!(customer_milestone_stamp -> customer (customer_id));
diesel::joinable!(customer_milestone_stamp -> milestone_definition (definition_id));
diesel::joinable!(customer_milestone_stamp -> tenant (tenant_id));
diesel::joinable!(customer_payment_method -> customer_connection (connection_id));
diesel::joinable!(customer_payment_method -> tenant (tenant_id));
diesel::joinable!(customer_portal_override -> customer (customer_id));
diesel::joinable!(customer_portal_override -> tenant (tenant_id));
diesel::joinable!(data_pipeline_destination -> tenant (tenant_id));
diesel::joinable!(data_pipeline_destination -> user (created_by));
diesel::joinable!(data_pipeline_run -> tenant (tenant_id));
diesel::joinable!(dead_letter_message -> tenant (tenant_id));
diesel::joinable!(dunning_policy -> tenant (tenant_id));
diesel::joinable!(email_kind_audience -> invoicing_entity (invoicing_entity_id));
diesel::joinable!(email_kind_audience -> tenant (tenant_id));
diesel::joinable!(email_send_claim -> sent_email (sent_email_id));
diesel::joinable!(email_send_claim -> tenant (tenant_id));
diesel::joinable!(entitlement -> feature (feature_id));
diesel::joinable!(entitlement -> resource (resource_id));
diesel::joinable!(entitlement -> resource_type (level_type_id));
diesel::joinable!(entitlement -> tenant (tenant_id));
diesel::joinable!(entitlement_override_notice -> tenant (tenant_id));
diesel::joinable!(entitlement_app_count -> customer (customer_id));
diesel::joinable!(entitlement_app_count -> feature (feature_id));
diesel::joinable!(entitlement_app_count -> resource (resource_id));
diesel::joinable!(entitlement_app_count -> tenant (tenant_id));
diesel::joinable!(entitlement_app_count_op -> customer (customer_id));
diesel::joinable!(entitlement_app_count_op -> feature (feature_id));
diesel::joinable!(entitlement_app_count_op -> tenant (tenant_id));
diesel::joinable!(entity_activity -> tenant (tenant_id));
diesel::joinable!(entity_list_view -> tenant (tenant_id));
diesel::joinable!(entity_list_view -> user (created_by));
diesel::joinable!(entity_list_view_default -> entity_list_view (view_id));
diesel::joinable!(entity_list_view_default -> tenant (tenant_id));
diesel::joinable!(entity_list_view_default -> user (user_id));
diesel::joinable!(feature -> billable_metric (metric_id));
diesel::joinable!(feature -> credit_unit (credit_unit_id));
diesel::joinable!(feature -> product (product_id));
diesel::joinable!(feature -> resource_type (level_resource_type_id));
diesel::joinable!(feature -> tenant (tenant_id));
diesel::joinable!(feature_quantity_limit -> feature (feature_id));
diesel::joinable!(feature_quantity_limit -> managed_quantity (managed_quantity_id));
diesel::joinable!(feature_request -> customer (customer_id));
diesel::joinable!(feature_request -> issued_license (license_id));
diesel::joinable!(feature_request -> subscription (subscription_id));
diesel::joinable!(feature_request -> tenant (tenant_id));
diesel::joinable!(feature_request_item -> add_on (add_on_id));
diesel::joinable!(feature_request_item -> feature (feature_id));
diesel::joinable!(feature_request_item -> feature_request (feature_request_id));
diesel::joinable!(feature_request_item -> plan (plan_id));
diesel::joinable!(feature_request_item -> product (product_id));
diesel::joinable!(feature_request_item -> tenant (tenant_id));
diesel::joinable!(invoice -> customer (customer_id));
diesel::joinable!(invoice -> invoicing_entity (invoicing_entity_id));
diesel::joinable!(invoice -> plan_version (plan_version_id));
diesel::joinable!(invoice -> tenant (tenant_id));
diesel::joinable!(invoice_annex_template -> tenant (tenant_id));
diesel::joinable!(invoice_carry_forward -> customer (customer_id));
diesel::joinable!(invoice_carry_forward -> invoicing_entity (invoicing_entity_id));
diesel::joinable!(invoice_carry_forward -> tenant (tenant_id));
diesel::joinable!(invoice_claims_moved -> invoice (invoice_id));
diesel::joinable!(invoice_claims_moved -> tenant (tenant_id));
diesel::joinable!(invoice_dunning_cancel -> customer (customer_id));
diesel::joinable!(invoice_dunning_cancel -> invoice (invoice_id));
diesel::joinable!(invoice_dunning_cancel -> subscription (subscription_id));
diesel::joinable!(invoice_dunning_cancel -> tenant (tenant_id));
diesel::joinable!(invoice_finalize_failure -> invoice (invoice_id));
diesel::joinable!(invoice_finalize_failure -> tenant (tenant_id));
diesel::joinable!(invoice_payment_reminder -> invoice (invoice_id));
diesel::joinable!(invoice_payment_reminder -> payment_reminder_sequence (sequence_id));
diesel::joinable!(invoice_payment_reminder -> tenant (tenant_id));
diesel::joinable!(invoice_usage_not_captured -> invoice (invoice_id));
diesel::joinable!(invoice_usage_not_captured -> tenant (tenant_id));
diesel::joinable!(invoice_usage_snapshot -> invoice (invoice_id));
diesel::joinable!(invoice_usage_snapshot -> tenant (tenant_id));
diesel::joinable!(invoicing_entity -> bank_account (bank_account_id));
diesel::joinable!(invoicing_entity -> tax_category (default_tax_category_id));
diesel::joinable!(invoicing_entity -> tenant (tenant_id));
diesel::joinable!(invoicing_entity_email_settings -> invoicing_entity (invoicing_entity_id));
diesel::joinable!(invoicing_entity_email_settings -> tenant (tenant_id));
diesel::joinable!(issued_license -> customer (customer_id));
diesel::joinable!(issued_license -> subscription (subscription_id));
diesel::joinable!(issued_license -> tenant (tenant_id));
diesel::joinable!(issued_license_ephemeral_activation -> issued_license (issued_license_id));
diesel::joinable!(journal_entry -> tenant (tenant_id));
diesel::joinable!(journal_line -> journal_entry (entry_id));
diesel::joinable!(ledger_account -> invoicing_entity (invoicing_entity_id));
diesel::joinable!(ledger_account -> tenant (tenant_id));
diesel::joinable!(ledger_account_mapping -> invoicing_entity (invoicing_entity_id));
diesel::joinable!(ledger_account_mapping -> product (product_id));
diesel::joinable!(ledger_account_mapping -> tenant (tenant_id));
diesel::joinable!(license_signing_key -> tenant (tenant_id));
diesel::joinable!(licensing_endpoint -> tenant (tenant_id));
diesel::joinable!(managed_quantity -> tenant (tenant_id));
diesel::joinable!(metric_target -> tenant (tenant_id));
diesel::joinable!(metric_target -> user (owner_user_id));
diesel::joinable!(metric_target_change -> tenant (tenant_id));
diesel::joinable!(metric_target_change -> user (actor_user_id));
diesel::joinable!(metric_target_snapshot -> metric_target (metric_target_id));
diesel::joinable!(metric_target_snapshot -> tenant (tenant_id));
diesel::joinable!(migration_campaign -> migration_source (source_id));
diesel::joinable!(migration_campaign -> tenant (tenant_id));
diesel::joinable!(migration_campaign_member -> migration_campaign (campaign_id));
diesel::joinable!(migration_campaign_member -> migration_customer (migration_customer_id));
diesel::joinable!(migration_campaign_member -> tenant (tenant_id));
diesel::joinable!(migration_campaign_send -> migration_campaign_member (member_id));
diesel::joinable!(migration_campaign_send -> tenant (tenant_id));
diesel::joinable!(migration_customer -> customer (customer_id));
diesel::joinable!(migration_customer -> migration_source (source_id));
diesel::joinable!(migration_customer -> tenant (tenant_id));
diesel::joinable!(migration_event -> migration_campaign (campaign_id));
diesel::joinable!(migration_event -> migration_source (source_id));
diesel::joinable!(migration_event -> migration_subscription (migration_subscription_id));
diesel::joinable!(migration_event -> tenant (tenant_id));
diesel::joinable!(migration_price_mapping -> migration_source (source_id));
diesel::joinable!(migration_price_mapping -> plan (plan_id));
diesel::joinable!(migration_price_mapping -> plan_version (plan_version_id));
diesel::joinable!(migration_price_mapping -> price_component (price_component_id));
diesel::joinable!(migration_price_mapping -> tenant (tenant_id));
diesel::joinable!(migration_shadow_period -> migration_source_invoice (source_invoice_id));
diesel::joinable!(migration_shadow_period -> migration_subscription (migration_subscription_id));
diesel::joinable!(migration_shadow_period -> tenant (tenant_id));
diesel::joinable!(migration_source -> invoicing_entity (invoicing_entity_id));
diesel::joinable!(migration_source -> tenant (tenant_id));
diesel::joinable!(migration_source_invoice -> migration_source (source_id));
diesel::joinable!(migration_source_invoice -> migration_subscription (migration_subscription_id));
diesel::joinable!(migration_source_invoice -> tenant (tenant_id));
diesel::joinable!(migration_subscription -> migration_customer (migration_customer_id));
diesel::joinable!(migration_subscription -> migration_source (source_id));
diesel::joinable!(migration_subscription -> subscription (subscription_id));
diesel::joinable!(migration_subscription -> tenant (tenant_id));
diesel::joinable!(migration_usage_snapshot -> migration_subscription (migration_subscription_id));
diesel::joinable!(migration_usage_snapshot -> tenant (tenant_id));
diesel::joinable!(milestone_definition -> tenant (tenant_id));
diesel::joinable!(named_portal_policy -> tenant (tenant_id));
diesel::joinable!(notification_channel -> tenant (tenant_id));
diesel::joinable!(notification_delivery -> notification_channel (channel_id));
diesel::joinable!(notification_delivery -> tenant (tenant_id));
diesel::joinable!(oauth_authorization_code -> oauth_grant (grant_id));
diesel::joinable!(oauth_grant -> oauth_client (client_id));
diesel::joinable!(oauth_grant -> organization (organization_id));
diesel::joinable!(oauth_grant -> tenant (tenant_id));
diesel::joinable!(oauth_grant -> user (user_id));
diesel::joinable!(oauth_token -> oauth_grant (grant_id));
diesel::joinable!(offer_application -> coupon (coupon_id));
diesel::joinable!(offer_application -> customer (customer_id));
diesel::joinable!(offer_application -> subscription (subscription_id));
diesel::joinable!(offer_application -> subscription_phase (phase_id));
diesel::joinable!(offer_application -> tenant (tenant_id));
diesel::joinable!(offer_application -> trial_offer (offer_id));
diesel::joinable!(offer_application_item -> offer_application (application_id));
diesel::joinable!(offer_application_item -> offer_grant (grant_id));
diesel::joinable!(offer_application_item -> tenant (tenant_id));
diesel::joinable!(offer_grant -> add_on (add_on_id));
diesel::joinable!(offer_grant -> coupon (coupon_id));
diesel::joinable!(offer_grant -> feature (feature_id));
diesel::joinable!(offer_grant -> tenant (tenant_id));
diesel::joinable!(offer_grant -> trial_offer (offer_id));
diesel::joinable!(org_security_audit_log -> organization (organization_id));
diesel::joinable!(organization_domain -> organization (organization_id));
diesel::joinable!(organization_invite -> organization (organization_id));
diesel::joinable!(organization_invite -> role (role_id));
diesel::joinable!(organization_invite -> user (invited_by));
diesel::joinable!(organization_member -> organization (organization_id));
diesel::joinable!(organization_member -> role (role_id));
diesel::joinable!(organization_member -> user (user_id));
diesel::joinable!(organization_milestone -> organization (organization_id));
diesel::joinable!(organization_milestone -> tenant (tenant_id));
diesel::joinable!(organization_sso_connection -> organization (organization_id));
diesel::joinable!(outbox_event -> tenant (tenant_id));
diesel::joinable!(password_reset_token -> user (user_id));
diesel::joinable!(payment_method_expiry_notice -> customer_payment_method (payment_method_id));
diesel::joinable!(payment_method_expiry_notice -> tenant (tenant_id));
diesel::joinable!(payment_reminder_sequence -> invoicing_entity (invoicing_entity_id));
diesel::joinable!(payment_reminder_sequence -> tenant (tenant_id));
diesel::joinable!(payment_reminder_step -> payment_reminder_sequence (sequence_id));
diesel::joinable!(payment_reminder_step -> tenant (tenant_id));
diesel::joinable!(payment_reversal_movement -> customer (customer_id));
diesel::joinable!(payment_reversal_movement -> invoice (invoice_id));
diesel::joinable!(payment_reversal_movement -> payment_transaction (payment_transaction_id));
diesel::joinable!(payment_reversal_movement -> tenant (tenant_id));
diesel::joinable!(payment_transaction -> checkout_session (checkout_session_id));
diesel::joinable!(payment_transaction -> credit_note (credit_note_id));
diesel::joinable!(payment_transaction -> customer_connection (pending_connection_id));
diesel::joinable!(payment_transaction -> customer_payment_method (payment_method_id));
diesel::joinable!(payment_transaction -> invoice (invoice_id));
diesel::joinable!(payment_transaction -> plan_version (pending_plan_version_id));
diesel::joinable!(payment_transaction -> tenant (tenant_id));
diesel::joinable!(plan -> product_family (product_family_id));
diesel::joinable!(plan -> resource_type (sold_for_resource_type_id));
diesel::joinable!(plan -> tenant (tenant_id));
diesel::joinable!(plan_change_settings -> tenant (tenant_id));
diesel::joinable!(plan_component_price -> plan_version_option (option_id));
diesel::joinable!(plan_component_price -> price (price_id));
diesel::joinable!(plan_component_price -> price_component (plan_component_id));
diesel::joinable!(plan_portal_policy -> named_portal_policy (portal_policy_id));
diesel::joinable!(plan_portal_policy -> plan (plan_id));
diesel::joinable!(plan_portal_policy -> tenant (tenant_id));
diesel::joinable!(plan_version -> tenant (tenant_id));
diesel::joinable!(plan_version_add_on -> add_on (add_on_id));
diesel::joinable!(plan_version_add_on -> plan_version (plan_version_id));
diesel::joinable!(plan_version_add_on -> price (price_id));
diesel::joinable!(plan_version_add_on -> tenant (tenant_id));
diesel::joinable!(plan_version_adjustment -> plan_version (plan_version_id));
diesel::joinable!(plan_version_adjustment_component -> product (product_id));
diesel::joinable!(plan_version_annex_template -> invoice_annex_template (annex_template_id));
diesel::joinable!(plan_version_annex_template -> plan_version (plan_version_id));
diesel::joinable!(plan_version_annex_template -> tenant (tenant_id));
diesel::joinable!(plan_version_option -> plan_version (plan_version_id));
diesel::joinable!(plan_version_option -> tenant (tenant_id));
diesel::joinable!(plan_version_phase -> plan_version (plan_version_id));
diesel::joinable!(plan_version_phase -> tenant (tenant_id));
diesel::joinable!(plan_version_term -> plan_version (plan_version_id));
diesel::joinable!(plan_version_term -> tenant (tenant_id));
diesel::joinable!(portal_policy -> tenant (tenant_id));
diesel::joinable!(portal_token -> tenant (tenant_id));
diesel::joinable!(price -> product (product_id));
diesel::joinable!(price -> tenant (tenant_id));
diesel::joinable!(price_component -> billable_metric (billable_metric_id));
diesel::joinable!(price_component -> plan_version (plan_version_id));
diesel::joinable!(price_component -> product (product_id));
diesel::joinable!(pricing_experiment -> tenant (tenant_id));
diesel::joinable!(pricing_experiment_candidate -> plan_version (plan_version_id));
diesel::joinable!(pricing_experiment_candidate -> pricing_experiment (experiment_id));
diesel::joinable!(pricing_experiment_candidate -> tenant (tenant_id));
diesel::joinable!(pricing_experiment_result -> customer (customer_id));
diesel::joinable!(pricing_experiment_result -> pricing_experiment (experiment_id));
diesel::joinable!(pricing_experiment_result -> pricing_experiment_candidate (candidate_id));
diesel::joinable!(pricing_experiment_result -> subscription (subscription_id));
diesel::joinable!(pricing_experiment_result -> tenant (tenant_id));
diesel::joinable!(product -> product_family (product_family_id));
diesel::joinable!(product -> tax_category (tax_category_id));
diesel::joinable!(product -> tenant (tenant_id));
diesel::joinable!(product_accounting -> invoicing_entity (invoicing_entity_id));
diesel::joinable!(product_accounting -> product (product_id));
diesel::joinable!(product_custom_tax -> custom_tax (custom_tax_id));
diesel::joinable!(product_custom_tax -> invoicing_entity (invoicing_entity_id));
diesel::joinable!(product_custom_tax -> product (product_id));
diesel::joinable!(product_family -> tenant (tenant_id));
diesel::joinable!(product_family_journey -> plan (signup_plan_id));
diesel::joinable!(product_family_journey -> product_family (product_family_id));
diesel::joinable!(product_family_journey -> tenant (tenant_id));
diesel::joinable!(promo_code_attempt -> customer (customer_id));
diesel::joinable!(promo_code_attempt -> tenant (tenant_id));
diesel::joinable!(purchase_link -> plan (plan_id));
diesel::joinable!(purchase_link -> tenant (tenant_id));
diesel::joinable!(purchase_link -> trial_offer (offer_id));
diesel::joinable!(purchase_link_session -> checkout_session (checkout_session_id));
diesel::joinable!(purchase_link_session -> customer (customer_id));
diesel::joinable!(purchase_link_session -> product_family (product_family_id));
diesel::joinable!(purchase_link_session -> purchase_link (purchase_link_id));
diesel::joinable!(purchase_link_session -> tenant (tenant_id));
diesel::joinable!(quote -> customer (customer_id));
diesel::joinable!(quote -> invoice (converted_to_invoice_id));
diesel::joinable!(quote -> plan (trial_plan_id));
diesel::joinable!(quote -> plan_version (plan_version_id));
diesel::joinable!(quote -> quote_template (template_id));
diesel::joinable!(quote -> tenant (tenant_id));
diesel::joinable!(quote_add_on -> add_on (add_on_id));
diesel::joinable!(quote_add_on -> price (price_id));
diesel::joinable!(quote_add_on -> product (product_id));
diesel::joinable!(quote_add_on -> quote (quote_id));
diesel::joinable!(quote_adjustment -> quote (quote_id));
diesel::joinable!(quote_approval -> quote (quote_id));
diesel::joinable!(quote_approval -> tenant (tenant_id));
diesel::joinable!(quote_approval_rule -> tenant (tenant_id));
diesel::joinable!(quote_attachment -> tenant (tenant_id));
diesel::joinable!(quote_comment -> quote (quote_id));
diesel::joinable!(quote_comment -> tenant (tenant_id));
diesel::joinable!(quote_contract_value -> quote (quote_id));
diesel::joinable!(quote_contract_value -> tenant (tenant_id));
diesel::joinable!(quote_component -> price (price_id));
diesel::joinable!(quote_component -> price_component (price_component_id));
diesel::joinable!(quote_component -> product (product_id));
diesel::joinable!(quote_component -> quote (quote_id));
diesel::joinable!(quote_coupon -> coupon (coupon_id));
diesel::joinable!(quote_coupon -> quote (quote_id));
diesel::joinable!(quote_draft -> customer (customer_id));
diesel::joinable!(quote_draft -> quote (quote_id));
diesel::joinable!(quote_draft -> tenant (tenant_id));
diesel::joinable!(quote_evidence_event -> quote (quote_id));
diesel::joinable!(quote_evidence_event -> tenant (tenant_id));
diesel::joinable!(quote_offer -> quote (quote_id));
diesel::joinable!(quote_offer -> tenant (tenant_id));
diesel::joinable!(quote_offer -> trial_offer (offer_id));
diesel::joinable!(quote_phase -> quote (quote_id));
diesel::joinable!(quote_phase -> tenant (tenant_id));
diesel::joinable!(quote_portal_access -> named_portal_policy (portal_policy_id));
diesel::joinable!(quote_portal_access -> quote (quote_id));
diesel::joinable!(quote_portal_access -> tenant (tenant_id));
diesel::joinable!(quote_recipient_engagement -> quote (quote_id));
diesel::joinable!(quote_recipient_engagement -> tenant (tenant_id));
diesel::joinable!(quote_revision -> quote (quote_id));
diesel::joinable!(quote_revision -> tenant (tenant_id));
diesel::joinable!(quote_signature -> quote (quote_id));
diesel::joinable!(quote_signature_certificate -> quote (quote_id));
diesel::joinable!(quote_signature_certificate -> tenant (tenant_id));
diesel::joinable!(quote_signature_otp -> quote (quote_id));
diesel::joinable!(quote_signature_otp -> tenant (tenant_id));
diesel::joinable!(quote_template -> tenant (tenant_id));
diesel::joinable!(quote_milestone -> quote (quote_id));
diesel::joinable!(quote_milestone -> tenant (tenant_id));
diesel::joinable!(quote_term -> quote (quote_id));
diesel::joinable!(quote_conversion_failure -> quote (quote_id));
diesel::joinable!(quote_conversion_failure -> tenant (tenant_id));
diesel::joinable!(quote_number_sequence -> tenant (tenant_id));
diesel::joinable!(quote_term -> tenant (tenant_id));
diesel::joinable!(quote_view -> quote (quote_id));
diesel::joinable!(quote_view -> tenant (tenant_id));
diesel::joinable!(rate_card -> billable_metric (metric_id));
diesel::joinable!(rate_card -> credit_unit (credit_unit_id));
diesel::joinable!(rate_card -> tenant (tenant_id));
diesel::joinable!(rate_card_sync_approval -> tenant (tenant_id));
diesel::joinable!(renewal_settings -> tenant (tenant_id));
diesel::joinable!(resource -> customer (customer_id));
diesel::joinable!(resource -> resource_type (resource_type_id));
diesel::joinable!(resource -> tenant (tenant_id));
diesel::joinable!(resource_type -> tenant (tenant_id));
diesel::joinable!(resource_type_key -> resource_type (resource_type_id));
diesel::joinable!(resource_type_key -> tenant (tenant_id));
diesel::joinable!(retention_offer -> coupon (coupon_id));
diesel::joinable!(retention_offer -> plan (plan_id));
diesel::joinable!(retention_offer -> tenant (tenant_id));
diesel::joinable!(retention_offer -> trial_offer (offer_id));
diesel::joinable!(retention_reason -> retention_offer (offer_id));
diesel::joinable!(retention_reason -> tenant (tenant_id));
diesel::joinable!(retention_session -> customer (customer_id));
diesel::joinable!(retention_session -> retention_offer (offer_id));
diesel::joinable!(retention_session -> retention_reason (reason_id));
diesel::joinable!(retention_session -> subscription (subscription_id));
diesel::joinable!(retention_session -> tenant (tenant_id));
diesel::joinable!(retention_settings -> tenant (tenant_id));
diesel::joinable!(revrec_contract -> tenant (tenant_id));
diesel::joinable!(revrec_contract_adjustment -> tenant (tenant_id));
diesel::joinable!(revrec_period -> tenant (tenant_id));
diesel::joinable!(datev_debtor -> customer (customer_id));
diesel::joinable!(datev_debtor -> invoicing_entity (invoicing_entity_id));
diesel::joinable!(datev_debtor -> tenant (tenant_id));
diesel::joinable!(datev_settings -> invoicing_entity (invoicing_entity_id));
diesel::joinable!(datev_settings -> tenant (tenant_id));
diesel::joinable!(revrec_settings -> invoicing_entity (invoicing_entity_id));
diesel::joinable!(revrec_settings -> tenant (tenant_id));
diesel::joinable!(role -> organization (organization_id));
diesel::joinable!(sandbox_pool_tenant -> tenant (tenant_id));
diesel::joinable!(sandbox_seed -> tenant (tenant_id));
diesel::joinable!(segment -> tenant (tenant_id));
diesel::joinable!(segment_member -> customer (customer_id));
diesel::joinable!(segment_member -> segment (segment_id));
diesel::joinable!(segment_member -> tenant (tenant_id));
diesel::joinable!(sent_email -> entity_activity (id));
diesel::joinable!(sent_email -> invoicing_entity (invoicing_entity_id));
diesel::joinable!(sent_email -> tenant (tenant_id));
diesel::joinable!(slot_transaction -> invoice (invoice_id));
diesel::joinable!(slot_transaction -> managed_quantity (managed_quantity_id));
diesel::joinable!(slot_transaction -> subscription (subscription_id));
diesel::joinable!(spend_limit -> customer (customer_id));
diesel::joinable!(spend_limit -> tenant (tenant_id));
diesel::joinable!(sql_api_key -> api_token (api_token_id));
diesel::joinable!(sql_api_key -> tenant (tenant_id));
diesel::joinable!(sql_query_run -> api_token (api_token_id));
diesel::joinable!(sql_query_run -> sql_query_schedule (schedule_id));
diesel::joinable!(sql_query_run -> sql_saved_query (saved_query_id));
diesel::joinable!(sql_query_run -> tenant (tenant_id));
diesel::joinable!(sql_query_run -> user (user_id));
diesel::joinable!(sql_query_schedule -> sql_saved_query (saved_query_id));
diesel::joinable!(sql_query_schedule -> tenant (tenant_id));
diesel::joinable!(sql_query_schedule -> user (created_by));
diesel::joinable!(sql_saved_query -> tenant (tenant_id));
diesel::joinable!(sql_saved_query -> user (created_by));
diesel::joinable!(stored_object -> tenant (tenant_id));
diesel::joinable!(subscription -> customer (customer_id));
diesel::joinable!(subscription -> plan_version (plan_version_id));
diesel::joinable!(subscription -> plan_version_option (plan_option_id));
diesel::joinable!(subscription -> tenant (tenant_id));
diesel::joinable!(subscription_add_on -> add_on (add_on_id));
diesel::joinable!(subscription_add_on -> price (price_id));
diesel::joinable!(subscription_add_on -> product (product_id));
diesel::joinable!(subscription_add_on -> subscription (subscription_id));
diesel::joinable!(subscription_adjustment -> subscription (subscription_id));
diesel::joinable!(subscription_change -> subscription (subscription_id));
diesel::joinable!(subscription_change -> tenant (tenant_id));
diesel::joinable!(subscription_component -> price (price_id));
diesel::joinable!(subscription_component -> price_component (price_component_id));
diesel::joinable!(subscription_component -> product (product_id));
diesel::joinable!(subscription_component -> subscription (subscription_id));
diesel::joinable!(subscription_ending -> subscription (subscription_id));
diesel::joinable!(subscription_ending -> tenant (tenant_id));
diesel::joinable!(subscription_event -> bi_mrr_movement_log (bi_mrr_movement_log_id));
diesel::joinable!(subscription_event -> subscription (subscription_id));
diesel::joinable!(subscription_excluded_component -> price_component (price_component_id));
diesel::joinable!(subscription_excluded_component -> subscription (subscription_id));
diesel::joinable!(subscription_phase -> subscription (subscription_id));
diesel::joinable!(subscription_phase -> subscription_change (change_id));
diesel::joinable!(subscription_phase -> tenant (tenant_id));
diesel::joinable!(subscription_plan_window -> subscription (subscription_id));
diesel::joinable!(subscription_plan_window -> tenant (tenant_id));
diesel::joinable!(subscription_plan_window_origin_pending -> subscription_plan_window (window_id));
diesel::joinable!(subscription_portal_access -> named_portal_policy (portal_policy_id));
diesel::joinable!(subscription_portal_access -> subscription (subscription_id));
diesel::joinable!(subscription_portal_access -> tenant (tenant_id));
diesel::joinable!(subscription_renewal_notice -> subscription (subscription_id));
diesel::joinable!(subscription_renewal_notice -> tenant (tenant_id));
diesel::joinable!(subscription_settlement_due -> subscription (subscription_id));
diesel::joinable!(subscription_settlement_due -> tenant (tenant_id));
diesel::joinable!(subscription_start_settled -> subscription (subscription_id));
diesel::joinable!(subscription_start_settled -> tenant (tenant_id));
diesel::joinable!(subscription_milestone -> subscription (subscription_id));
diesel::joinable!(subscription_milestone -> tenant (tenant_id));
diesel::joinable!(subscription_term -> subscription (subscription_id));
diesel::joinable!(subscription_term -> subscription_phase (renewal_phase_id));
diesel::joinable!(subscription_term -> tenant (tenant_id));
diesel::joinable!(subscription_timeline_item -> add_on (add_on_id));
diesel::joinable!(subscription_timeline_item -> subscription (subscription_id));
diesel::joinable!(subscription_timeline_item -> tenant (tenant_id));
diesel::joinable!(subscription_trial -> plan (trial_plan_id));
diesel::joinable!(subscription_trial -> plan_version (without_card_plan_version_id));
diesel::joinable!(subscription_trial -> subscription (subscription_id));
diesel::joinable!(subscription_trial_notice -> subscription (subscription_id));
diesel::joinable!(subscription_trial_notice -> tenant (tenant_id));
diesel::joinable!(subscription_trial -> tenant (tenant_id));
diesel::joinable!(subscription_trial -> trial_offer (trial_offer_id));
diesel::joinable!(subscription_usage_filter -> subscription (subscription_id));
diesel::joinable!(subscription_usage_filter -> tenant (tenant_id));
diesel::joinable!(tax_category -> tenant (tenant_id));
diesel::joinable!(tenant -> organization (organization_id));
diesel::joinable!(tenant_module -> tenant (tenant_id));
diesel::joinable!(trial_offer -> tenant (tenant_id));
diesel::joinable!(trial_redemption -> customer (customer_id));
diesel::joinable!(trial_redemption -> plan (plan_id));
diesel::joinable!(trial_redemption -> product_family (product_family_id));
diesel::joinable!(trial_redemption -> subscription (subscription_id));
diesel::joinable!(trial_redemption -> tenant (tenant_id));
diesel::joinable!(trial_redemption -> trial_offer (trial_offer_id));
diesel::joinable!(usage_alert_state -> tenant (tenant_id));
diesel::joinable!(usage_fold -> billable_metric (billable_metric_id));
diesel::joinable!(usage_fold -> customer (customer_id));
diesel::joinable!(usage_fold -> tenant (tenant_id));
diesel::joinable!(usage_monitor_state -> tenant (tenant_id));
diesel::joinable!(user_passkey -> user (user_id));
diesel::joinable!(volume_agreement -> customer (owner_customer_id));
diesel::joinable!(volume_agreement -> tenant (tenant_id));
diesel::joinable!(volume_agreement_basis -> billable_metric (billable_metric_id));
diesel::joinable!(volume_agreement_basis -> volume_agreement (agreement_id));
diesel::joinable!(volume_agreement_invoice_basis -> invoice (invoice_id));
diesel::joinable!(volume_agreement_invoice_basis -> volume_agreement (agreement_id));
diesel::joinable!(volume_agreement_member -> subscription (subscription_id));
diesel::joinable!(volume_agreement_member -> volume_agreement (agreement_id));
diesel::joinable!(volume_agreement_metric -> billable_metric (billable_metric_id));
diesel::joinable!(volume_agreement_metric -> volume_agreement (agreement_id));
diesel::joinable!(volume_agreement_quote -> quote (quote_id));
diesel::joinable!(volume_agreement_quote -> volume_agreement (agreement_id));
diesel::joinable!(webauthn_challenge -> user (user_id));
diesel::joinable!(webhook_in_event -> connector (provider_config_id));
diesel::joinable!(webhook_out_attempt -> webhook_out_delivery (delivery_id));
diesel::joinable!(webhook_out_delivery -> tenant (tenant_id));
diesel::joinable!(webhook_out_delivery -> webhook_out_endpoint (endpoint_id));
diesel::joinable!(webhook_out_delivery -> webhook_out_message (message_id));
diesel::joinable!(webhook_out_endpoint -> tenant (tenant_id));
diesel::joinable!(webhook_out_message -> tenant (tenant_id));
diesel::joinable!(webhook_out_message_version -> webhook_out_message (message_id));
diesel::joinable!(webhook_out_retired_secret -> tenant (tenant_id));
diesel::joinable!(webhook_out_retired_secret -> webhook_out_endpoint (endpoint_id));
diesel::joinable!(workflow -> tenant (tenant_id));
diesel::joinable!(workflow_run -> tenant (tenant_id));
diesel::joinable!(workflow_run -> workflow (workflow_id));
diesel::joinable!(workflow_run -> workflow_version (version_id));
diesel::joinable!(workflow_event_sample -> tenant (tenant_id));
diesel::joinable!(workflow_step_run -> tenant (tenant_id));
diesel::joinable!(workflow_step_run -> workflow_run (run_id));
diesel::joinable!(workflow_usage -> tenant (tenant_id));
diesel::joinable!(workflow_version -> tenant (tenant_id));
diesel::joinable!(rollout -> plan (source_plan_id));
diesel::joinable!(rollout -> plan_version (target_plan_version_id));
diesel::joinable!(rollout -> tenant (tenant_id));
diesel::joinable!(rollout_event -> rollout (rollout_id));
diesel::joinable!(rollout_event -> tenant (tenant_id));
diesel::joinable!(rollout_subscription -> customer (customer_id));
diesel::joinable!(rollout_subscription -> rollout (rollout_id));
diesel::joinable!(rollout_subscription -> subscription (subscription_id));
diesel::joinable!(rollout_subscription -> tenant (tenant_id));
diesel::joinable!(subscription_phase -> rollout (rollout_id));
diesel::joinable!(subscription_term -> rollout (renewal_rollout_id));
