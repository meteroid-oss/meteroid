ALTER TABLE customer
    DROP COLUMN electronic_address_scheme,
    DROP COLUMN electronic_address;

ALTER TABLE invoicing_entity
    DROP COLUMN electronic_address_scheme,
    DROP COLUMN electronic_address;
