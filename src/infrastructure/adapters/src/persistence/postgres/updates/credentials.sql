-- Single-ID envelopes. Stack revisions are paged separately by (stackid, id).
-- Required envelopes must reach the validator even when malformed.
DECLARE citadel_envelopes NO SCROLL CURSOR FOR
WITH envelopes AS (
    SELECT 1 AS kind, secretid AS id, encryptedvalue AS envelope FROM public.internalsecretvalues
    UNION ALL
    SELECT 3, id, protectedconfiguration FROM public.credentials
    UNION ALL
    SELECT 4, id, clientsecretciphertext FROM public.oidcproviders WHERE clientsecretciphertext IS NOT NULL
    UNION ALL
    SELECT 5, id, protectedtotpsecret FROM public.mfasetupsessions
    UNION ALL
    SELECT 6, userid, protectedtotpsecret FROM public.usermfasettings
    UNION ALL
    SELECT 7, id, url FROM public.alertchannels
    UNION ALL
    SELECT 8, id, webhook#>>'{secret}' FROM public.scripts WHERE webhook#>>'{secret}' IS NOT NULL
    UNION ALL
    SELECT 9, id, webhook#>>'{secret}' FROM public.backuppolicies WHERE webhook#>>'{secret}' IS NOT NULL
    UNION ALL
    SELECT 10, id, webhook#>>'{secret}' FROM public.buildprojects WHERE webhook#>>'{secret}' IS NOT NULL
    UNION ALL
    SELECT 11, id, webhook#>>'{secret}' FROM public.gitrepositories WHERE webhook#>>'{secret}' IS NOT NULL
    UNION ALL
    SELECT 12, id, spec#>>'{Webhook,Secret}' FROM public.stackreleases WHERE spec#>>'{Webhook,Secret}' IS NOT NULL
    UNION ALL
    SELECT 13, id, lastappliedspec#>>'{Webhook,Secret}' FROM public.stacks WHERE lastappliedspec#>>'{Webhook,Secret}' IS NOT NULL
    UNION ALL
    SELECT 14, id, healthappliedspec#>>'{Webhook,Secret}' FROM public.stacks WHERE healthappliedspec#>>'{Webhook,Secret}' IS NOT NULL
    UNION ALL
    SELECT 15, id, spec#>>'{Webhook,Secret}' FROM public.swarmservices WHERE spec#>>'{Webhook,Secret}' IS NOT NULL
    UNION ALL
    SELECT 16, id, lastappliedspec#>>'{Webhook,Secret}' FROM public.swarmservices WHERE lastappliedspec#>>'{Webhook,Secret}' IS NOT NULL
)
SELECT kind, id, envelope, (SELECT jsonb_build_array(method,destination,mountpath,materialrevision,to_jsonb(c)->>'providerproject',to_jsonb(c)->>'providerenvironment',to_jsonb(c)->>'providerconfig') FROM public.credentials c WHERE kind=3 AND c.id=envelopes.id) FROM envelopes;
