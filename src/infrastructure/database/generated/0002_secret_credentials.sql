DO $$
BEGIN
    IF EXISTS (SELECT FROM secretproviders) THEN
        RAISE EXCEPTION 'This catalog requires an empty Vault provider store';
    END IF;
END $$;

ALTER TABLE credentials DROP CONSTRAINT credential_method,
    ADD COLUMN mountpath text,
    ADD CONSTRAINT credential_method CHECK (
        (usage = 'Git' AND method IN ('Basic','Token','SshKey')) OR
        (usage = 'Registry' AND method IN ('DockerHub','GitHub','Custom')) OR
        (usage = 'SecretProvider' AND method = 'VaultKvV2')),
    ADD CONSTRAINT credential_mount CHECK (
        (method = 'VaultKvV2' AND mountpath IS NOT NULL AND mountpath <> '') OR
        (method <> 'VaultKvV2' AND mountpath IS NULL)),
    ADD CONSTRAINT credential_id_method UNIQUE (id, method);

ALTER TABLE secretdefinitions DROP CONSTRAINT fk_secretdefinitions_secretproviders_providerid;
ALTER TABLE secretdefinitions RENAME COLUMN providerid TO credentialid;
ALTER INDEX ix_secretdefinitions_providerid RENAME TO ix_secretdefinitions_credentialid;
ALTER TABLE secretdefinitions
    ADD COLUMN credentialmethod text GENERATED ALWAYS AS
        (CASE WHEN providertype='VaultCompatibleKvV2' THEN 'VaultKvV2' END) STORED,
    ADD CONSTRAINT fk_secret_credential FOREIGN KEY(credentialid,credentialmethod)
        REFERENCES credentials(id,method) ON DELETE RESTRICT,
    ADD CONSTRAINT definition_source CHECK (
        (providertype='InternalEncrypted' AND credentialid IS NULL AND externalpath IS NULL
            AND externalkey IS NULL AND externalversion IS NULL) OR
        (providertype='VaultCompatibleKvV2' AND credentialid IS NOT NULL
            AND nullif(externalpath,'') IS NOT NULL AND nullif(externalkey,'') IS NOT NULL
            AND (externalversion IS NULL OR externalversion>0)));

DROP INDEX ix_resourcebindings_scope_name_global;
DROP INDEX ix_resourcebindings_scope_resourceid_name;
DROP INDEX ix_resourcebindings_global_lower_name;
CREATE UNIQUE INDEX ix_resourcebindings_global_lower_name ON resourcebindings (lower(name))
    WHERE scope='Global' AND resourceid IS NULL;
CREATE UNIQUE INDEX ix_resourcebindings_local_lower_name ON resourcebindings (scope,resourceid,lower(name))
    WHERE resourceid IS NOT NULL;
ALTER TABLE resourcebindings ADD CONSTRAINT binding_target CHECK ((scope='Global')=(resourceid IS NULL)),
    ADD CONSTRAINT binding_delivery CHECK (targetpath IS NULL AND
        (secretdeliverymode IS NULL OR secretdeliverymode='EnvironmentVariable'));

ALTER TABLE secretdefinitions ADD COLUMN isinline boolean NOT NULL DEFAULT false;
ALTER TABLE secretusegrants ADD COLUMN consumerowned boolean NOT NULL DEFAULT false;
CREATE INDEX ix_secretusegrants_target ON secretusegrants (scope, resourceid, secretid);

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
           ELSE '{}'::jsonb END
    FROM winners b
    LEFT JOIN secretdefinitions d ON d.id=b.secretid
    LEFT JOIN internalsecretvalues i ON i.secretid=b.secretid
    LEFT JOIN credentials p ON p.id=d.credentialid
    ORDER BY lower(b.name)
$$;

DROP TABLE secretproviders;

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions)
VALUES ('4c64f607-ab83-478b-b740-2ab141ebad26', 1, 11, '30000000-0000-0000-0000-000000000002', 0);
