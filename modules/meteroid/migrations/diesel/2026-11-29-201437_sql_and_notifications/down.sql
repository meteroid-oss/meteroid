DROP TABLE notification_delivery;
ALTER TABLE sql_query_schedule DROP COLUMN only_if_rows, DROP COLUMN channel_ids;
ALTER TABLE sql_api_key DROP COLUMN saved_queries_only;
