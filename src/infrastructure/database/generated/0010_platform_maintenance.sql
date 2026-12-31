-- Keep the administrator's choice separate from the current availability.
ALTER TABLE platforms
    ADD COLUMN availability jsonb NOT NULL DEFAULT '{"enabled":true,"windows":[]}',
    ADD COLUMN nexttransition timestamptz;
CREATE INDEX ix_platforms_nexttransition ON platforms (nexttransition)
    WHERE nexttransition IS NOT NULL;
