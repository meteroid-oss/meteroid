SET LOCAL lock_timeout = '5s';

-- BT-34 / BT-49: where a party receives e-invoices, as a CEF EAS scheme and an address
-- under it (a French PPF directory address is scheme 0225, SIREN[_SIRET[_code]]).
ALTER TABLE customer
    ADD COLUMN electronic_address_scheme TEXT,
    ADD COLUMN electronic_address TEXT,
    ADD CONSTRAINT customer_electronic_address_pair
        CHECK ((electronic_address_scheme IS NULL) = (electronic_address IS NULL));

ALTER TABLE invoicing_entity
    ADD COLUMN electronic_address_scheme TEXT,
    ADD COLUMN electronic_address TEXT,
    ADD CONSTRAINT invoicing_entity_electronic_address_pair
        CHECK ((electronic_address_scheme IS NULL) = (electronic_address IS NULL));
