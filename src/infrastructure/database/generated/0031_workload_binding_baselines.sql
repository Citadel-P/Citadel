-- Only a successful full Apply promotes the sources observed during resolution.
ALTER TABLE deployments ADD COLUMN applyingbindings jsonb, ADD COLUMN lastappliedbindings jsonb;
ALTER TABLE stacks ADD COLUMN applyingbindings jsonb, ADD COLUMN lastappliedbindings jsonb;
ALTER TABLE swarmservices ADD COLUMN applyingbindings jsonb, ADD COLUMN lastappliedbindings jsonb;

CREATE FUNCTION workload_binding_sources(workload text, owner_id uuid, keys text[])
RETURNS TABLE(id uuid, name text, kind text, scope text, value text, secretid uuid,
              secretdeliverymode text, targetpath text, allowed boolean, revision jsonb)
LANGUAGE sql STABLE AS $$
    SELECT DISTINCT ON (lower(b.name)) b.id,b.name,b.kind,b.scope,b.value,b.secretid,b.secretdeliverymode,b.targetpath,
           b.secretid IS NULL OR EXISTS (
               SELECT 1 FROM secretusegrants g WHERE g.secretid=b.secretid
                 AND ((g.scope='Global' AND g.resourceid='00000000-0000-0000-0000-000000000000')
                      OR (g.scope=workload AND g.resourceid=owner_id))
           ),
           jsonb_build_object('id',b.id,'name',b.name,'secret',b.secretid,
               'delivery',b.secretdeliverymode,'target',b.targetpath,
               'variable',CASE WHEN b.kind='Variable' THEN encode(sha256(convert_to(b.value,'UTF8')),'hex') END,
               'definition',extract(epoch FROM d.updatedat),'rotation',extract(epoch FROM i.updatedat))
    FROM resourcebindings b
    LEFT JOIN secretdefinitions d ON d.id=b.secretid
    LEFT JOIN internalsecretvalues i ON i.secretid=b.secretid
    WHERE ((b.scope='Global' AND b.resourceid IS NULL) OR (b.scope=workload AND b.resourceid=owner_id))
      AND (keys IS NULL OR lower(b.name)=ANY(keys))
    ORDER BY lower(b.name), (b.scope='Global'), b.createdat DESC, b.id DESC
$$;

CREATE FUNCTION workload_binding_status(workload text, owner_id uuid, baseline jsonb)
RETURNS text LANGUAGE sql STABLE STRICT AS $$
    SELECT CASE WHEN baseline <> '{}'::jsonb THEN (
        SELECT CASE
            WHEN bool_or(old.value ? 'source' AND (
                b.id IS NULL OR NOT b.allowed OR
                (old.value->>'linked' = 'true' AND (
                    old.value#>>'{source,id}' IS DISTINCT FROM b.id::text OR
                    old.value#>>'{source,secret}' IS DISTINCT FROM b.secretid::text
                )) OR (b.kind='Secret' AND b.secretdeliverymode IS DISTINCT FROM 'EnvironmentVariable')
            )) THEN 'Missing'
            WHEN bool_or(old.value->'source' IS DISTINCT FROM b.revision) THEN 'Changed'
        END
        FROM jsonb_each(baseline) old
        LEFT JOIN workload_binding_sources(workload, owner_id, ARRAY(SELECT jsonb_object_keys(baseline))) b
            ON lower(b.name)=old.key
    ) END
$$;
