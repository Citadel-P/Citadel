-- A remote definition must never have a second, local source of values.
DO $$
BEGIN
    IF EXISTS (SELECT FROM internalsecretvalues i JOIN secretdefinitions d ON d.id=i.secretid
               WHERE d.providertype <> 'InternalEncrypted') THEN
        RAISE EXCEPTION 'External secrets with local values detected. Reconcile the conflicting definitions and reattach their consumers on the previous build before upgrading.';
    END IF;
END $$;

ALTER TABLE credentials DROP CONSTRAINT credential_method,
    ADD COLUMN providerproject text,
    ADD COLUMN providerenvironment text,
    ADD COLUMN providerconfig text,
    ADD CONSTRAINT credential_method CHECK (
        (usage='Git' AND method IN ('Basic','Token','SshKey')) OR
        (usage='Registry' AND method IN ('DockerHub','GitHub','Custom')) OR
        (usage='SecretProvider' AND method IN ('VaultKvV2','Infisical','Doppler'))),
    ADD CONSTRAINT credential_provider_scope CHECK (
        CASE method
        WHEN 'Infisical' THEN destination LIKE 'https://_%'
            AND nullif(btrim(providerproject),'') IS NOT NULL
            AND nullif(btrim(providerenvironment),'') IS NOT NULL AND providerconfig IS NULL
        WHEN 'Doppler' THEN destination='https://api.doppler.com'
            AND nullif(btrim(providerproject),'') IS NOT NULL
            AND nullif(btrim(providerconfig),'') IS NOT NULL AND providerenvironment IS NULL
        ELSE providerproject IS NULL AND providerenvironment IS NULL AND providerconfig IS NULL END);

ALTER TABLE secretdefinitions DROP CONSTRAINT fk_secret_credential,
    DROP CONSTRAINT definition_source, DROP COLUMN credentialmethod;
ALTER TABLE secretdefinitions
    ADD COLUMN credentialmethod text GENERATED ALWAYS AS
        (CASE providertype WHEN 'VaultCompatibleKvV2' THEN 'VaultKvV2'
            WHEN 'Infisical' THEN 'Infisical' WHEN 'Doppler' THEN 'Doppler' END) STORED,
    ADD CONSTRAINT fk_secret_credential FOREIGN KEY(credentialid,credentialmethod)
        REFERENCES credentials(id,method) ON DELETE RESTRICT,
    ADD CONSTRAINT definition_source CHECK (
        (providertype='InternalEncrypted' AND credentialid IS NULL AND externalpath IS NULL
            AND externalkey IS NULL AND externalversion IS NULL) OR
        (credentialmethod IS NOT NULL AND credentialid IS NOT NULL
            AND nullif(externalkey,'') IS NOT NULL AND
            CASE providertype
            WHEN 'VaultCompatibleKvV2' THEN nullif(externalpath,'') IS NOT NULL
                AND (externalversion IS NULL OR externalversion>0)
            WHEN 'Infisical' THEN externalpath IS NOT NULL AND externalpath LIKE '/%'
                AND externalversion IS NULL
            WHEN 'Doppler' THEN externalpath IS NULL AND externalversion IS NULL
            ELSE false END)),
    ADD CONSTRAINT secret_id_provider UNIQUE (id,providertype);

ALTER TABLE internalsecretvalues DROP CONSTRAINT fk_internalsecretvalues_secretdefinitions_secretid,
    ADD COLUMN internalprovider text GENERATED ALWAYS AS ('InternalEncrypted'::text) STORED,
    ADD CONSTRAINT fk_internalsecretvalues_secretdefinitions_secretid
        FOREIGN KEY(secretid,internalprovider) REFERENCES secretdefinitions(id,providertype) ON DELETE CASCADE;

CREATE OR REPLACE FUNCTION workload_binding_sources(workload text, owner_id uuid, keys text[]) RETURNS TABLE(id uuid, name text, kind text, scope text, value text, secretid uuid, secretdeliverymode text, targetpath text, allowed boolean, revision jsonb)
    LANGUAGE sql STABLE
    AS $$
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
                   d.credentialid,
                   p.destination,p.mountpath,
                   regexp_replace(btrim(d.externalpath,'/'), '/+', '/', 'g'),
                   d.externalkey, d.externalversion
               )::text,'UTF8')),'hex'))
           WHEN d.providertype IN ('Infisical','Doppler') THEN
               jsonb_build_object('remote',encode(sha256(convert_to(jsonb_build_array(
                   d.providertype,d.credentialid,p.destination,p.providerproject,
                   p.providerenvironment,p.providerconfig,d.externalpath,d.externalkey
               )::text,'UTF8')),'hex'))
           ELSE '{}'::jsonb END
    FROM winners b
    LEFT JOIN secretdefinitions d ON d.id=b.secretid
    LEFT JOIN internalsecretvalues i ON i.secretid=b.secretid
    LEFT JOIN credentials p ON p.id=d.credentialid
    ORDER BY lower(b.name)
$$;
