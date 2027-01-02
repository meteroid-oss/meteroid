SET LOCAL lock_timeout = '5s';

-- ADR-0029: a customer's billing days start at midnight in its timezone. Every existing
-- customer and entity keeps UTC, so no existing period, invoice or date moves.
ALTER TABLE invoicing_entity ADD COLUMN IF NOT EXISTS timezone TEXT NOT NULL DEFAULT 'UTC';

-- The entity's timezone is the one its email settings held for the reminder send hour: reminders
-- now go out in each customer's timezone, and the entity's is the default of its new customers.
-- A name this release refuses (a fixed offset, one Postgres does not know) leaves UTC; the other
-- names of UTC and the legacy names are stored as `Timezone` parses them.
-- invoicing_entity_email_settings.timezone stays for the previous release while both run: it
-- reads and writes it. Drop it once no release relies on it.
WITH named AS (
    SELECT s.invoicing_entity_id AS id, btrim(s.timezone) AS name
    FROM invoicing_entity_email_settings s
    WHERE s.timezone IS NOT NULL AND btrim(s.timezone) <> ''
),
utc_names(name) AS (
    VALUES
        ('Etc/GMT'), ('Etc/GMT+0'), ('Etc/GMT-0'), ('Etc/GMT0'), ('Etc/Greenwich'),
        ('Etc/UCT'), ('Etc/Universal'), ('Etc/UTC'), ('Etc/Zulu'), ('GMT'),
        ('GMT+0'), ('GMT-0'), ('GMT0'), ('Greenwich'), ('UCT'),
        ('Universal'), ('UTC'), ('Zulu')
),
legacy(name, zone) AS (
    VALUES
        ('Africa/Asmera', 'Africa/Nairobi'),
        ('America/Argentina/ComodRivadavia', 'America/Argentina/Catamarca'),
        ('America/Buenos_Aires', 'America/Argentina/Buenos_Aires'),
        ('America/Catamarca', 'America/Argentina/Catamarca'),
        ('America/Cordoba', 'America/Argentina/Cordoba'),
        ('America/Fort_Wayne', 'America/Indiana/Indianapolis'),
        ('America/Godthab', 'America/Nuuk'),
        ('America/Indianapolis', 'America/Indiana/Indianapolis'),
        ('America/Jujuy', 'America/Argentina/Jujuy'),
        ('America/Knox_IN', 'America/Indiana/Knox'),
        ('America/Louisville', 'America/Kentucky/Louisville'),
        ('America/Mendoza', 'America/Argentina/Mendoza'),
        ('America/Rosario', 'America/Argentina/Cordoba'),
        ('Antarctica/South_Pole', 'Pacific/Auckland'),
        ('Asia/Ashkhabad', 'Asia/Ashgabat'),
        ('Asia/Calcutta', 'Asia/Kolkata'),
        ('Asia/Choibalsan', 'Asia/Ulaanbaatar'),
        ('Asia/Chungking', 'Asia/Shanghai'),
        ('Asia/Dacca', 'Asia/Dhaka'),
        ('Asia/Katmandu', 'Asia/Kathmandu'),
        ('Asia/Macao', 'Asia/Macau'),
        ('Asia/Rangoon', 'Asia/Yangon'),
        ('Asia/Saigon', 'Asia/Ho_Chi_Minh'),
        ('Asia/Thimbu', 'Asia/Thimphu'),
        ('Asia/Ujung_Pandang', 'Asia/Makassar'),
        ('Asia/Ulan_Bator', 'Asia/Ulaanbaatar'),
        ('Atlantic/Faeroe', 'Atlantic/Faroe'),
        ('Australia/ACT', 'Australia/Sydney'),
        ('Australia/LHI', 'Australia/Lord_Howe'),
        ('Australia/North', 'Australia/Darwin'),
        ('Australia/NSW', 'Australia/Sydney'),
        ('Australia/Queensland', 'Australia/Brisbane'),
        ('Australia/South', 'Australia/Adelaide'),
        ('Australia/Tasmania', 'Australia/Hobart'),
        ('Australia/Victoria', 'Australia/Melbourne'),
        ('Australia/West', 'Australia/Perth'),
        ('Brazil/Acre', 'America/Rio_Branco'),
        ('Brazil/DeNoronha', 'America/Noronha'),
        ('Brazil/East', 'America/Sao_Paulo'),
        ('Brazil/West', 'America/Manaus'),
        ('Canada/Atlantic', 'America/Halifax'),
        ('Canada/Central', 'America/Winnipeg'),
        ('Canada/Eastern', 'America/Toronto'),
        ('Canada/Mountain', 'America/Edmonton'),
        ('Canada/Newfoundland', 'America/St_Johns'),
        ('Canada/Pacific', 'America/Vancouver'),
        ('Canada/Saskatchewan', 'America/Regina'),
        ('Canada/Yukon', 'America/Whitehorse'),
        ('CET', 'Europe/Brussels'),
        ('Chile/Continental', 'America/Santiago'),
        ('Chile/EasterIsland', 'Pacific/Easter'),
        ('CST6CDT', 'America/Chicago'),
        ('Cuba', 'America/Havana'),
        ('EET', 'Europe/Athens'),
        ('Egypt', 'Africa/Cairo'),
        ('Eire', 'Europe/Dublin'),
        ('EST', 'America/Panama'),
        ('EST5EDT', 'America/New_York'),
        ('Europe/Kiev', 'Europe/Kyiv'),
        ('Europe/Uzhgorod', 'Europe/Kyiv'),
        ('Europe/Zaporozhye', 'Europe/Kyiv'),
        ('GB', 'Europe/London'),
        ('GB-Eire', 'Europe/London'),
        ('Hongkong', 'Asia/Hong_Kong'),
        ('HST', 'Pacific/Honolulu'),
        ('Iceland', 'Africa/Abidjan'),
        ('Iran', 'Asia/Tehran'),
        ('Israel', 'Asia/Jerusalem'),
        ('Jamaica', 'America/Jamaica'),
        ('Japan', 'Asia/Tokyo'),
        ('Kwajalein', 'Pacific/Kwajalein'),
        ('Libya', 'Africa/Tripoli'),
        ('MET', 'Europe/Brussels'),
        ('Mexico/BajaNorte', 'America/Tijuana'),
        ('Mexico/BajaSur', 'America/Mazatlan'),
        ('Mexico/General', 'America/Mexico_City'),
        ('MST', 'America/Phoenix'),
        ('MST7MDT', 'America/Denver'),
        ('Navajo', 'America/Denver'),
        ('NZ', 'Pacific/Auckland'),
        ('NZ-CHAT', 'Pacific/Chatham'),
        ('Pacific/Enderbury', 'Pacific/Kanton'),
        ('Pacific/Ponape', 'Pacific/Guadalcanal'),
        ('Pacific/Truk', 'Pacific/Port_Moresby'),
        ('Poland', 'Europe/Warsaw'),
        ('Portugal', 'Europe/Lisbon'),
        ('PRC', 'Asia/Shanghai'),
        ('PST8PDT', 'America/Los_Angeles'),
        ('ROC', 'Asia/Taipei'),
        ('ROK', 'Asia/Seoul'),
        ('Singapore', 'Asia/Singapore'),
        ('Turkey', 'Europe/Istanbul'),
        ('US/Alaska', 'America/Anchorage'),
        ('US/Aleutian', 'America/Adak'),
        ('US/Arizona', 'America/Phoenix'),
        ('US/Central', 'America/Chicago'),
        ('US/East-Indiana', 'America/Indiana/Indianapolis'),
        ('US/Eastern', 'America/New_York'),
        ('US/Hawaii', 'Pacific/Honolulu'),
        ('US/Indiana-Starke', 'America/Indiana/Knox'),
        ('US/Michigan', 'America/Detroit'),
        ('US/Mountain', 'America/Denver'),
        ('US/Pacific', 'America/Los_Angeles'),
        ('US/Samoa', 'Pacific/Pago_Pago'),
        ('W-SU', 'Europe/Moscow'),
        ('WET', 'Europe/Lisbon')
),
resolved AS (
    SELECT n.id,
           CASE
               WHEN n.name IN (SELECT name FROM utc_names) THEN 'UTC'
               ELSE coalesce((SELECT l.zone FROM legacy l WHERE l.name = n.name), n.name)
           END AS zone
    FROM named n
)
UPDATE invoicing_entity e
SET timezone = r.zone
FROM resolved r
WHERE r.id = e.id
  AND (
      r.zone = 'UTC'
      OR (
          r.zone NOT LIKE 'Etc/%'
          AND r.zone !~ '^(GMT|UTC|UT)?[-+−][0-9]'
          AND EXISTS (SELECT 1 FROM pg_timezone_names t WHERE t.name = r.zone)
      )
  );

-- This release writes it at creation, from the entity. The default serves the previous
-- release while both run: it inserts customers without the column.
ALTER TABLE customer ADD COLUMN IF NOT EXISTS timezone TEXT NOT NULL DEFAULT 'UTC';

-- The zones a customer was on before `timezone`, oldest first, each until the instant the next
-- one began: [{"timezone": "UTC", "valid_until": "2027-03-01T00:00:00Z"}]. Null for a customer
-- that never moved. A scheduled switch is its last entry, with a `valid_until` still ahead.
ALTER TABLE customer ADD COLUMN IF NOT EXISTS timezone_history JSONB NULL;
COMMENT ON COLUMN customer.timezone IS
    'The zone from the last switch onward, so the upcoming one while a switch is scheduled. Read it through customer_zone_at, never alone.';

-- The zone of an instant. Every query asks this one function: a customer that never moved
-- answers from `timezone` without reading its history.
CREATE OR REPLACE FUNCTION customer_zone_in_history(timezone TEXT, history JSONB, at TIMESTAMPTZ)
    RETURNS TEXT
    LANGUAGE sql STABLE PARALLEL SAFE
AS $$
    SELECT coalesce(
        (SELECT e ->> 'timezone' FROM jsonb_array_elements(history) e
         WHERE (e ->> 'valid_until')::timestamptz > at
         ORDER BY (e ->> 'valid_until')::timestamptz
         LIMIT 1),
        timezone)
$$;
CREATE OR REPLACE FUNCTION customer_zone_at(timezone TEXT, history JSONB, at TIMESTAMPTZ)
    RETURNS TEXT
    LANGUAGE sql STABLE PARALLEL SAFE
AS $$
    SELECT CASE WHEN history IS NULL THEN timezone
                ELSE customer_zone_in_history(timezone, history, at) END
$$;

-- Whether this server reads `tz`: the cross-tenant sweeps read every customer's day here, and a
-- zone the release knows but the server's zone data does not would fail them for every tenant.
CREATE OR REPLACE FUNCTION timezone_is_known(tz TEXT) RETURNS BOOLEAN
    LANGUAGE plpgsql STABLE STRICT
AS $$
BEGIN
    PERFORM now() AT TIME ZONE tz;
    RETURN true;
EXCEPTION WHEN invalid_parameter_value THEN
    RETURN false;
END $$;

-- A reminder already scheduled was stamped at the send hour in the entity's email-settings zone;
-- this release sends at that hour in the customer's zone, UTC for every existing customer. It
-- keeps its day: a step for Dec 10 at 09:00 New York goes at 09:00 UTC on Dec 10, not Dec 11.
UPDATE invoice_payment_reminder r
SET next_reminder_at = (r.next_reminder_at AT TIME ZONE 'UTC' AT TIME ZONE s.timezone)::date
    + make_interval(hours => s.reminder_send_hour)
FROM invoice i
JOIN invoicing_entity_email_settings s ON s.invoicing_entity_id = i.invoicing_entity_id
WHERE i.id = r.invoice_id
  AND r.next_reminder_at IS NOT NULL
  AND s.timezone IS NOT NULL
  AND btrim(s.timezone) <> ''
  AND timezone_is_known(s.timezone);

-- A customer's zones are ones the server reads; a history is a non-empty list of zones, ordered
-- by `valid_until`, none followed by itself.
CREATE OR REPLACE FUNCTION customer_timezone_history_is_valid(timezone TEXT, history JSONB)
    RETURNS BOOLEAN
    LANGUAGE sql STABLE
AS $$
    SELECT timezone_is_known(timezone) AND (history IS NULL OR (
        jsonb_typeof(history) = 'array'
        AND jsonb_array_length(history) > 0
        AND NOT EXISTS (
            SELECT 1
            FROM (
                SELECT e ->> 'timezone' AS zone,
                       e ->> 'valid_until' AS until,
                       lead(e ->> 'timezone', 1, timezone) OVER w AS next_zone,
                       lag((e ->> 'valid_until')::timestamptz) OVER w AS previous_until,
                       (e ->> 'valid_until')::timestamptz AS until_at
                FROM jsonb_array_elements(history) WITH ORDINALITY AS t(e, position)
                WINDOW w AS (ORDER BY position)
            ) entry
            WHERE entry.zone IS NULL
               OR entry.until IS NULL
               OR entry.zone = entry.next_zone
               OR entry.previous_until >= entry.until_at
               OR NOT timezone_is_known(entry.zone)
        )
    ))
$$;
ALTER TABLE customer DROP CONSTRAINT IF EXISTS customer_timezone_history_valid;
ALTER TABLE customer ADD CONSTRAINT customer_timezone_history_valid
    CHECK (customer_timezone_history_is_valid(timezone, timezone_history));

-- The customer's day an instant falls on. SQL only ever asks this; when a day starts is decided
-- in Rust (`TimezoneHistory::start_of`).
CREATE OR REPLACE FUNCTION billing_day(tz TEXT, at TIMESTAMPTZ) RETURNS DATE
    LANGUAGE sql STABLE STRICT PARALLEL SAFE
AS $$ SELECT (at AT TIME ZONE tz)::date $$;

-- A subscription's ACTIVATED event is dated on its customer's day, as its other events are.
CREATE OR REPLACE FUNCTION emit_subscription_activated_event() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO subscription_event (id, event_type, created_at, applies_to, subscription_id, mrr_delta, bi_mrr_movement_log_id, details)
    VALUES (
        uuidv7(),
        'ACTIVATED',
        (now() AT TIME ZONE 'UTC'),
        (SELECT billing_day(
                    customer_zone_at(c.timezone, c.timezone_history, NEW.activated_at AT TIME ZONE 'UTC'),
                    NEW.activated_at AT TIME ZONE 'UTC')
         FROM customer c WHERE c.id = NEW.customer_id),
        NEW.id,
        NULL,
        NULL,
        NULL
    );
    RETURN NULL;
END $$;

-- The customer of the event that started a workflow run: a wait until a bare date starts at
-- that customer's midnight.
ALTER TABLE workflow_run ADD COLUMN IF NOT EXISTS customer_id UUID NULL;

-- A credit note's issue day: the customer's day it was finalized on, read by its number, PDF,
-- exports and tax report alike. Notes finalized before this release were all on UTC.
ALTER TABLE credit_note ADD COLUMN IF NOT EXISTS issue_date DATE NULL;
UPDATE credit_note SET issue_date = (finalized_at AT TIME ZONE 'UTC')::date
WHERE finalized_at IS NOT NULL AND issue_date IS NULL;

-- The previous release finalizes notes without an issue day while both run: it is filled in on
-- the customer's calendar.
CREATE OR REPLACE FUNCTION fill_credit_note_issue_date() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.finalized_at IS NOT NULL AND NEW.issue_date IS NULL THEN
        NEW.issue_date := (
            SELECT billing_day(
                       customer_zone_at(c.timezone, c.timezone_history, NEW.finalized_at),
                       NEW.finalized_at)
            FROM customer c WHERE c.id = NEW.customer_id);
    END IF;
    RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS credit_note_issue_date ON credit_note;
CREATE TRIGGER credit_note_issue_date BEFORE INSERT OR UPDATE OF finalized_at, issue_date ON credit_note
    FOR EACH ROW EXECUTE FUNCTION fill_credit_note_issue_date();
ALTER TABLE credit_note DROP CONSTRAINT IF EXISTS credit_note_issue_date_when_finalized;
ALTER TABLE credit_note ADD CONSTRAINT credit_note_issue_date_when_finalized
    CHECK ((finalized_at IS NULL) = (issue_date IS NULL));
