-- Linking and importing recapture the selection at save time. Their temporary
-- records follow the authenticated credential. Other approvals stay short-lived.
ALTER TABLE hoststackreviews
    DROP CONSTRAINT hoststackreviews_check,
    ADD CONSTRAINT hoststackreviews_lifetime CHECK (
        expiresat > issuedat AND
        (purpose IN ('Link', 'Import') OR expiresat <= issuedat + interval '5 minutes')
    );
