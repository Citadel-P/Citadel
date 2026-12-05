ALTER TABLE platforms
    ADD COLUMN workloadpolicy jsonb NOT NULL DEFAULT '{"mode":"Evaluate","protections":["Privileged","EngineControlMount","HostNamespaces","HostDevices","HostStorage","AdditionalCapabilities","ConfinementOverride","NoNewPrivileges","UnsafeSysctls"],"restrictLimits":false}'::jsonb,
    ADD COLUMN policyrevision bigint NOT NULL DEFAULT 0,
    ADD COLUMN policychangedat timestamptz,
    ADD COLUMN policychangedby uuid;
ALTER TABLE platforms ALTER COLUMN workloadpolicy SET DEFAULT '{"mode":"Enforced","protections":["Privileged","EngineControlMount","HostNamespaces","HostDevices","HostStorage","AdditionalCapabilities","ConfinementOverride","NoNewPrivileges","UnsafeSysctls"],"restrictLimits":false}'::jsonb;

CREATE TABLE workloadassessments (
    platformid uuid NOT NULL REFERENCES platforms(id) ON DELETE CASCADE,
    deploymentid uuid UNIQUE REFERENCES deployments(id) ON DELETE CASCADE,
    stackid uuid UNIQUE REFERENCES stacks(id) ON DELETE CASCADE,
    swarmserviceid uuid UNIQUE REFERENCES swarmservices(id) ON DELETE CASCADE,
    policyrevision bigint NOT NULL,
    evaluatedat timestamptz NOT NULL,
    findings text[] NOT NULL CHECK (cardinality(findings) <= 64),
    CHECK (num_nonnulls(deploymentid, stackid, swarmserviceid) = 1)
);
CREATE INDEX ix_workloadassessments_platform ON workloadassessments(platformid);
ALTER TABLE swarmnoderuntimeprojectionstates ADD COLUMN hostupdates jsonb;

CREATE TABLE workloadlimitexceptions (
    id uuid PRIMARY KEY,
    platformid uuid NOT NULL REFERENCES platforms(id) ON DELETE CASCADE,
    deploymentid uuid REFERENCES deployments(id) ON DELETE CASCADE,
    stackid uuid REFERENCES stacks(id) ON DELETE CASCADE,
    swarmserviceid uuid REFERENCES swarmservices(id) ON DELETE CASCADE,
    servicename text,
    metric text NOT NULL CHECK (metric IN ('Cpu','Memory')),
    maximum bigint NOT NULL CHECK (maximum > 0),
    principalid uuid REFERENCES actors(id) ON DELETE CASCADE,
    reason text NOT NULL CHECK (length(trim(reason)) BETWEEN 1 AND 500),
    createdby uuid NOT NULL,
    createdat timestamptz NOT NULL DEFAULT now(),
    expiresat timestamptz,
    revokedat timestamptz,
    CHECK (num_nonnulls(deploymentid, stackid, swarmserviceid) = 1),
    CHECK ((stackid IS NULL) = (servicename IS NULL))
);
CREATE INDEX ix_workloadlimitexceptions_target ON workloadlimitexceptions
    (platformid, (COALESCE(deploymentid, stackid, swarmserviceid)), createdat DESC);

-- Only hosts with a successful PackageKit observation have an evaluation deadline.
CREATE TABLE hostupdatealertstates (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    platformid uuid NOT NULL REFERENCES platforms(id) ON DELETE CASCADE,
    nodeid text NOT NULL,
    queriedat timestamptz NOT NULL,
    refreshedat timestamptz NOT NULL,
    securitycount bigint CHECK (securitycount >= 0),
    dueat timestamptz NOT NULL DEFAULT now(),
    UNIQUE (platformid, nodeid)
);
CREATE INDEX ix_hostupdatealertstates_due ON hostupdatealertstates(dueat, id);

INSERT INTO alertrules(id,name,type,severity,status,createdbyactorid,limitedto,quiethours,createdat)
VALUES
('019d0000-0001-7000-8001-000000000027', 'Host security updates available', 'PlatformHostSecurityUpdatesAvailable', 'Warning', 'Enabled', '00000000-0000-0000-0000-000000000001', '[]', '[]', TIMESTAMPTZ '2026-01-01T00:00:00Z'),
('019d0000-0001-7000-8001-000000000028', 'Host update checks stale', 'PlatformHostUpdateChecksStale', 'Warning', 'Disabled', '00000000-0000-0000-0000-000000000001', '[]', '[]', TIMESTAMPTZ '2026-01-01T00:00:00Z');

ALTER TABLE platforms ADD COLUMN policyreviewkey uuid NOT NULL DEFAULT gen_random_uuid();
ALTER TABLE workloadassessments ADD COLUMN hostrequests jsonb NOT NULL DEFAULT '[]';
ALTER TABLE workloadlimitexceptions
    DROP CONSTRAINT workloadlimitexceptions_metric_check,
    ALTER COLUMN maximum DROP NOT NULL,
    ADD COLUMN hostrequest jsonb,
    ADD CHECK (
        (metric IN ('Cpu','Memory') AND maximum IS NOT NULL AND hostrequest IS NULL)
        OR (metric IN ('HostNetwork','HostDevice') AND maximum IS NULL AND hostrequest IS NOT NULL)
    );

ALTER TABLE workloadassessments ADD COLUMN complete boolean NOT NULL DEFAULT true;
UPDATE workloadassessments SET complete=false WHERE stackid IS NOT NULL;
ALTER TABLE stacks ADD COLUMN lastappliedcontainers text[] NOT NULL DEFAULT '{}';

UPDATE platforms SET workloadpolicy=jsonb_set(workloadpolicy,'{protections}',(workloadpolicy->'protections')-'NoNewPrivileges')
WHERE platformdescriptor->>'$type'='DockerSwarm' AND policyrevision=0 AND workloadpolicy->>'mode'='Evaluate';

CREATE FUNCTION retained_host_updates(previous jsonb, incoming jsonb) RETURNS jsonb
LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE
        WHEN previous->>'queriedAt' IS NULL THEN incoming
        WHEN (incoming->>'queriedAt')::timestamptz < (previous->>'queriedAt')::timestamptz THEN previous
        WHEN incoming->>'queriedAt' IS NULL OR (incoming->>'unavailable')::boolean THEN
            previous || jsonb_build_object('checking', COALESCE((incoming->>'checking')::boolean,false),
                'unavailable',COALESCE((incoming->>'unavailable')::boolean,true))
        ELSE incoming END
$$;

ALTER TABLE workloadlimitexceptions
    DROP CONSTRAINT workloadlimitexceptions_check2,
    ADD CONSTRAINT workloadlimitexceptions_metric_evidence CHECK (
        (metric IN ('Cpu','Memory') AND maximum IS NOT NULL AND hostrequest IS NULL)
        OR (metric IN ('HostNetwork','HostDevice','HostPath') AND maximum IS NULL AND hostrequest IS NOT NULL)
    );

CREATE TABLE containerpolicyfindings (
    containerid uuid PRIMARY KEY REFERENCES containers(id) ON DELETE CASCADE,
    dockercontainerid text NOT NULL,
    platformid uuid NOT NULL REFERENCES platforms(id) ON DELETE CASCADE,
    deploymentid uuid REFERENCES deployments(id) ON DELETE CASCADE,
    stackid uuid REFERENCES stacks(id) ON DELETE CASCADE,
    operationid uuid NOT NULL,
    policyrevision bigint NOT NULL,
    evaluatedat timestamptz NOT NULL,
    findings text[] NOT NULL CHECK (cardinality(findings) <= 64),
    CHECK (num_nonnulls(deploymentid, stackid) = 1)
);
CREATE INDEX ix_containerpolicyfindings_platform ON containerpolicyfindings(platformid);

ALTER TABLE workloadassessments ADD COLUMN findingservices jsonb NOT NULL DEFAULT '{}'::jsonb;

ALTER TABLE stacks ADD COLUMN applyfindings text[] NOT NULL DEFAULT '{}' CHECK (cardinality(applyfindings) <= 64);

ALTER TABLE deployments ADD COLUMN applyfindings jsonb NOT NULL DEFAULT '[]'::jsonb;

CREATE UNIQUE INDEX ux_activityevents_policy_evaluation
ON activityevents(resourceid,eventtype,((info::jsonb)->>'operation_id'))
WHERE eventtype IN ('DeploymentPolicyEvaluated','StackPolicyEvaluated');

ALTER TABLE stacks ADD COLUMN stateoperationid uuid;
ALTER TABLE stacks ADD COLUMN appliedservicemounts jsonb NOT NULL DEFAULT '[]';
