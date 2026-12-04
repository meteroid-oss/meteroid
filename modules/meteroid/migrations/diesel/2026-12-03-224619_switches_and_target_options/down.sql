ALTER TABLE subscription_trial DROP COLUMN without_card_option;
ALTER TABLE trial_offer
    DROP COLUMN without_card_option,
    DROP COLUMN fallback_option;
ALTER TABLE retention_offer DROP COLUMN plan_option;
ALTER TABLE product_family_journey
    DROP COLUMN page_currencies,
    DROP COLUMN page_options;
