-- Inventory could finish an Apply without promoting its staged sources.
UPDATE swarmservices SET lastappliedbindings=applyingbindings, applyingbindings=NULL
WHERE operationkind='Apply' AND operationstate='Completed' AND applyingbindings IS NOT NULL;

CREATE INDEX ix_resourcebindings_global_lower_name ON resourcebindings (lower(name))
    WHERE scope='Global' AND resourceid IS NULL;

CREATE OR REPLACE FUNCTION workload_binding_sources(workload text, owner_id uuid, keys text[])
RETURNS TABLE(id uuid, name text, kind text, scope text, value text, secretid uuid,
              secretdeliverymode text, targetpath text, allowed boolean, revision jsonb)
LANGUAGE sql STABLE AS $$
    -- Keep the keyed global lookup indexable even with a generic plan. Only discovery
    -- passes NULL keys. Choose the winner before checking grants or reading metadata.
    WITH candidates AS (
        SELECT * FROM resourcebindings WHERE scope=workload AND resourceid=owner_id
          AND (keys IS NULL OR lower(name)=ANY(keys))
        UNION ALL
        SELECT * FROM resourcebindings WHERE scope='Global' AND resourceid IS NULL
          AND lower(name)=ANY(keys)
        UNION ALL
        SELECT * FROM resourcebindings WHERE scope='Global' AND resourceid IS NULL AND keys IS NULL
    ), winners AS (
        SELECT DISTINCT ON (lower(name)) * FROM candidates
        ORDER BY lower(name), (scope='Global'), createdat DESC, id DESC
    )
    SELECT b.id,b.name,b.kind,b.scope,b.value,b.secretid,b.secretdeliverymode,b.targetpath,
           b.secretid IS NULL OR EXISTS (
               SELECT 1 FROM secretusegrants g WHERE g.secretid=b.secretid
                 AND ((g.scope='Global' AND g.resourceid='00000000-0000-0000-0000-000000000000')
                      OR (g.scope=workload AND g.resourceid=owner_id))
           ),
           jsonb_build_object('id',b.id,'name',b.name,'secret',b.secretid,
               'delivery',b.secretdeliverymode,'target',b.targetpath,
               'variable',CASE WHEN b.kind='Variable' THEN encode(sha256(convert_to(b.value,'UTF8')),'hex') END,
               'rotation',extract(epoch FROM i.updatedat))
           || CASE WHEN d.providertype='VaultCompatibleKvV2' THEN
               jsonb_build_object('vault',encode(sha256(convert_to(jsonb_build_array(
                   d.providerid,
                   rtrim(btrim(coalesce(p.configuration::jsonb->>'Address',p.configuration::jsonb->>'address'), E' \t\n\r'), '/'),
                   regexp_replace(btrim(coalesce(p.configuration::jsonb->>'MountPath',p.configuration::jsonb->>'mountPath'),'/'), '/+', '/', 'g'),
                   regexp_replace(btrim(d.externalpath,'/'), '/+', '/', 'g'),
                   d.externalkey, d.externalversion
               )::text,'UTF8')),'hex'))
           ELSE '{}'::jsonb END
    FROM winners b
    LEFT JOIN secretdefinitions d ON d.id=b.secretid
    LEFT JOIN internalsecretvalues i ON i.secretid=b.secretid
    LEFT JOIN secretproviders p ON p.id=d.providerid
    ORDER BY lower(b.name)
$$;

CREATE OR REPLACE FUNCTION workload_binding_status(workload text, owner_id uuid, baseline jsonb)
RETURNS text LANGUAGE sql STABLE STRICT
-- Lists call this once per workload. Reuse the indexed plan instead of planning
-- the source query for every different array of keys. Apply and discovery keep
-- their normal planner settings.
SET plan_cache_mode = force_generic_plan AS $$
    SELECT CASE WHEN baseline <> '{}'::jsonb THEN (
        SELECT CASE
            WHEN bool_or(
                (b.id IS NULL AND old.value ? 'source') OR NOT b.allowed OR
                (b.kind='Secret' AND (b.secretid IS NULL OR b.secretdeliverymode IS DISTINCT FROM 'EnvironmentVariable')) OR
                (old.value->>'linked' = 'true' AND (
                    old.value#>>'{source,id}' IS DISTINCT FROM b.id::text OR
                    old.value#>>'{source,secret}' IS DISTINCT FROM b.secretid::text
                ))
            ) THEN 'Missing'
            -- Ignore the old display metadata timestamp. Earlier Vault snapshots
            -- lack a selector digest and require one full redeployment.
            WHEN bool_or((old.value->'source') - 'definition' IS DISTINCT FROM b.revision) THEN 'Changed'
        END
        FROM jsonb_each(baseline) old
        LEFT JOIN workload_binding_sources(workload, owner_id, ARRAY(SELECT jsonb_object_keys(baseline))) b
            ON lower(b.name)=old.key
    ) END
$$;
