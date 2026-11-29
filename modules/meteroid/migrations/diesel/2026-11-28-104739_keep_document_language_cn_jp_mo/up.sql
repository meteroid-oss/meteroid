-- CN and JP entities resolved to en-US before zh-CN and ja-JP bundles existed, and MO
-- still does; pin what they were issuing in so their documents keep their language.
UPDATE invoicing_entity
SET invoicing_language = 'en-US'
WHERE (invoicing_language IS NULL OR btrim(invoicing_language) = '')
  AND country IN ('CN', 'JP', 'MO');
