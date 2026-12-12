SET LOCAL lock_timeout = '5s';

-- The card's price as written, by option and currency (`PlanPricingPage::custom_prices`).
ALTER TABLE plan ADD COLUMN IF NOT EXISTS pricing_custom_prices JSONB NOT NULL DEFAULT '[]';
