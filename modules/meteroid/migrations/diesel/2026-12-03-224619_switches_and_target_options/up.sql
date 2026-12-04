SET LOCAL lock_timeout = '5s';

-- What a product line's pricing page lets a visitor switch between, in order, the first shown
-- first: option aliases and currency codes. NULL: those its plans sell.
ALTER TABLE product_family_journey
    ADD COLUMN page_options    TEXT[],
    ADD COLUMN page_currencies TEXT[];

-- The option a switch to another plan moves to, by alias (kept across versions). NULL: the
-- subscription's own when sold in its currency, else the one billing on the same period, else
-- the first sold.
ALTER TABLE retention_offer ADD COLUMN plan_option TEXT;
ALTER TABLE trial_offer
    ADD COLUMN fallback_option     TEXT,
    ADD COLUMN without_card_option TEXT;
ALTER TABLE subscription_trial ADD COLUMN IF NOT EXISTS without_card_option TEXT;
