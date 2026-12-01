SET LOCAL lock_timeout = '5s';

-- The contract term a plan version's subscriptions and quotes start with (ADR-0022 §2): a quote
-- term's shape, counted from each subscription's billing start.
CREATE TABLE plan_version_term (
    plan_version_id         UUID PRIMARY KEY REFERENCES plan_version (id) ON DELETE CASCADE,
    tenant_id               UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    term_months             INTEGER   NOT NULL CHECK (term_months BETWEEN 1 AND 120),
    auto_renew              BOOLEAN   NOT NULL,
    renewal_months          INTEGER   NOT NULL CHECK (renewal_months BETWEEN 1 AND 120),
    notice_days             INTEGER   NOT NULL DEFAULT 0 CHECK (notice_days >= 0),
    uplift_percent          NUMERIC CHECK (uplift_percent >= 0),
    cancellation            TEXT      NOT NULL DEFAULT 'ANYTIME'
        CHECK (cancellation IN ('ANYTIME', 'AT_TERM_END', 'WITH_FEE')),
    termination_fee_subunit BIGINT,
    termination_fee_percent NUMERIC,
    updated_at              TIMESTAMP NOT NULL,
    CONSTRAINT plan_version_term_termination_fee_check
        CHECK ((cancellation = 'WITH_FEE') = (num_nonnulls(termination_fee_subunit, termination_fee_percent) = 1)
            AND coalesce(termination_fee_subunit, 0) >= 0
            AND coalesce(termination_fee_percent, 0) BETWEEN 0 AND 100)
);

CREATE INDEX plan_version_term_tenant_idx ON plan_version_term (tenant_id);

-- The volume agreement a quote's subscription joins when the quote converts (ADR-0021, ADR-0022 §1).
CREATE TABLE volume_agreement_quote (
    quote_id     UUID PRIMARY KEY REFERENCES quote (id) ON DELETE CASCADE,
    tenant_id    UUID NOT NULL,
    agreement_id UUID NOT NULL,
    FOREIGN KEY (agreement_id, tenant_id) REFERENCES volume_agreement (id, tenant_id) ON DELETE CASCADE
);
CREATE INDEX volume_agreement_quote_agreement_idx ON volume_agreement_quote (agreement_id);
