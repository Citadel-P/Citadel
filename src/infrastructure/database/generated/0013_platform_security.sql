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

ALTER TABLE stacks ADD COLUMN lastappliedgitcommitsha text;

-- A recorded applied definition identifies the source of a completed full Apply.
UPDATE stacks s
SET lastappliedgitcommitsha = COALESCE(r.source->>'ResolvedCommitSha', r.source->>'resolvedCommitSha')
FROM stackreleases r
WHERE s.currentstackreleaseid = r.id
  AND s.healthappliedplatformid = r.platformid
  AND s.healthappliedspec IS NOT NULL
  AND s.stacksource = 'Git';

-- The requested Stack state command, kept with stateoperationid for recovery and Activity.
ALTER TABLE stacks ADD COLUMN stateaction text
    CHECK (stateaction IN ('Start','Stop','Pause','Resume','Restart'));

-- Revision materialized for this webhook attempt; the incoming SHA is optional.
ALTER TABLE stackwebhookdeployqueue ADD COLUMN resolvedcommitsha text;

-- A replacement holds its new namespace alongside the deployed one until it finishes.
ALTER TABLE stackswarmnamespacereservations
    DROP CONSTRAINT pk_stackswarmnamespacereservations,
    ADD PRIMARY KEY USING INDEX ix_stackswarmnamespacereservations_platform_namespace,
    ADD COLUMN applyingreleaseid uuid,
    ADD COLUMN importedownerid uuid,
    ADD COLUMN importedcontainers text[] NOT NULL DEFAULT '{}',
    ADD COLUMN verifiednetworks text[] NOT NULL DEFAULT '{}';
CREATE INDEX ix_stack_project_reservations_stack ON stackswarmnamespacereservations (stackid);

-- Older Compose imports only linked container inventory. Preserve an unambiguous
-- project before a failed replacement can remove its last attached container.
INSERT INTO stackswarmnamespacereservations(stackid, platformid, namespace, createdat)
SELECT DISTINCT c.stackid, c.platformid, c.stack, now()
FROM containers c
WHERE c.stackid IS NOT NULL AND c.stack IS NOT NULL AND NOT c.isswarmtask AND NOT c.issystem
  AND NOT EXISTS (SELECT 1 FROM stackswarmnamespacereservations r WHERE r.stackid=c.stackid)
  AND NOT EXISTS (SELECT 1 FROM containers other WHERE other.stackid=c.stackid
      AND other.stack IS NOT NULL AND NOT other.isswarmtask
      AND (other.platformid,other.stack)<>(c.platformid,c.stack))
  AND NOT EXISTS (SELECT 1 FROM containers other WHERE other.platformid=c.platformid
      AND other.stack=c.stack AND NOT other.isswarmtask AND other.stackid IS DISTINCT FROM c.stackid)
ON CONFLICT(platformid,namespace) DO NOTHING;

ALTER TABLE stackwebhookdeployqueue ADD COLUMN comparepaths boolean NOT NULL DEFAULT false;

-- Freeze the Docker identities linked at upgrade time. Runtime can then
-- verify an imported workload's former owner even after inventory refreshes.
ALTER TABLE stackswarmnamespacereservations
    ADD COLUMN importedservices text[] NOT NULL DEFAULT '{}';

UPDATE stackswarmnamespacereservations r
SET importedcontainers = ARRAY(
    SELECT c.dockercontainerid FROM containers c
    WHERE c.platformid=r.platformid AND c.stack=r.namespace AND c.stackid=r.stackid
      AND c.deploymentid IS NULL AND NOT c.isswarmtask AND NOT c.issystem
    ORDER BY c.dockercontainerid)
WHERE cardinality(r.importedcontainers)=0 AND r.importedownerid IS NULL;

UPDATE stackswarmnamespacereservations r
SET importedservices = ARRAY(
    SELECT s.dockerserviceid FROM swarmserviceprojections s
    WHERE s.platformid=r.platformid AND s.dockerstacknamespace=r.namespace
      AND s.stackid=r.stackid AND s.swarmserviceid IS NULL
      AND s.ownership='CitadelStack' AND NOT s.isstale
    ORDER BY s.dockerserviceid);

-- An unavailable Swarm manager retains the last service-to-Stack association.
-- These IDs are candidates only. Runtime verifies live IDs, namespace and ownership.
UPDATE stackswarmnamespacereservations r
SET importedservices = ARRAY(
    SELECT DISTINCT service_id FROM (
        SELECT unnest(r.importedservices) AS service_id
        UNION ALL
        SELECT s.dockerserviceid FROM swarmserviceprojections s
        WHERE s.platformid=r.platformid AND s.dockerstacknamespace=r.namespace
          AND s.stackid=r.stackid AND s.swarmserviceid IS NULL AND s.ownership='CitadelStack'
    ) candidates ORDER BY service_id)
WHERE EXISTS (SELECT 1 FROM swarmserviceprojections s
    WHERE s.platformid=r.platformid AND s.dockerstacknamespace=r.namespace AND s.stackid=r.stackid
      AND s.swarmserviceid IS NULL AND s.ownership='CitadelStack'
      AND NOT (s.dockerserviceid=ANY(r.importedservices)));

-- Older imports could store only the display name in Citadel and the actual
-- Docker project in the reservation. Repair the active and applied specs only when that
-- reservation proves a unique deployed identity on the same platform.
WITH repaired AS (
    UPDATE stackreleases release
    SET spec = jsonb_set(release.spec - 'projectName', '{ProjectName}', to_jsonb(r.namespace))
    FROM stacks s
    JOIN stackswarmnamespacereservations r ON r.stackid = s.id
    WHERE release.id = s.currentstackreleaseid AND release.stackid = s.id
      AND r.platformid = release.platformid AND r.applyingreleaseid IS NULL
      AND jsonb_typeof(release.spec) = 'object'
      AND r.namespace COLLATE "C" ~ '^[a-z0-9][a-z0-9_-]{0,62}$'
      AND COALESCE(release.spec->>'ProjectName', release.spec->>'projectName') IS NULL
      AND r.namespace <> COALESCE(NULLIF(trim(both '-' from regexp_replace(
          lower(s.name COLLATE "C"), '[^a-z0-9_-]', '-', 'g')), ''), 'stack-' || replace(s.id::text, '-', ''))
      AND NOT EXISTS (SELECT 1 FROM stackswarmnamespacereservations other
          WHERE other.stackid = s.id AND (other.platformid, other.namespace) <> (r.platformid, r.namespace))
    RETURNING release.stackid, release.platformid, r.namespace
)
UPDATE stacks s
SET healthappliedspec = jsonb_set(s.healthappliedspec - 'projectName', '{ProjectName}', to_jsonb(repaired.namespace))
FROM repaired
WHERE s.id = repaired.stackid AND s.healthappliedplatformid = repaired.platformid
  AND jsonb_typeof(s.healthappliedspec) = 'object'
  AND COALESCE(s.healthappliedspec->>'ProjectName', s.healthappliedspec->>'projectName') IS NULL;

-- A current runtime observation, independent of admission findings and approvals.
CREATE TABLE workloadsecuritychecks (
    id uuid PRIMARY KEY,
    platformid uuid NOT NULL REFERENCES platforms ON DELETE CASCADE,
    deploymentid uuid UNIQUE REFERENCES deployments ON DELETE CASCADE,
    stackid uuid UNIQUE REFERENCES stacks ON DELETE CASCADE,
    swarmserviceid uuid UNIQUE REFERENCES swarmservices ON DELETE CASCADE,
    generation bigint NOT NULL DEFAULT 1,
    acknowledged bigint NOT NULL DEFAULT 0,
    dueat timestamptz NOT NULL DEFAULT now(),
    attempt uuid,
    manual boolean NOT NULL DEFAULT false,
    lastattemptat timestamptz,
    completedat timestamptz,
    observedat timestamptz,
    revision bigint,
    outcome text NOT NULL DEFAULT 'Pending',
    failures integer NOT NULL DEFAULT 0,
    findings text[] NOT NULL DEFAULT '{}',
    truncated boolean NOT NULL DEFAULT false,
    validuntil timestamptz,
    continuation jsonb,
    bindinghash text,
    securityhash text,
    raisedlimits boolean NOT NULL DEFAULT false,
    previouslybound boolean NOT NULL DEFAULT false,
    CHECK (num_nonnulls(deploymentid, stackid, swarmserviceid)=1 AND id=coalesce(deploymentid,stackid,swarmserviceid))
);
CREATE INDEX ix_workloadsecuritychecks_due ON workloadsecuritychecks(platformid,dueat,id);

-- A Stack reservation follows the deployed project even when a draft targets another host.
CREATE VIEW security_workloads AS
SELECT d.id,d.name,d.platformid,1 AS kind,d.controlstate='Processing' AS busy,
       d.status IN ('Created','Pending') AND NOT EXISTS(SELECT FROM workloadsecuritychecks c WHERE c.id=d.id AND c.previouslybound) AND NOT EXISTS(SELECT FROM containers c WHERE c.deploymentid=d.id) AS draft
FROM deployments d
UNION ALL
SELECT s.id,s.name,coalesce(n.platformid,s.healthappliedplatformid,r.platformid),2,
       s.controlstate='Processing',n.stackid IS NULL AND s.healthappliedplatformid IS NULL AND r.status IN ('Created','Pending')
FROM stacks s LEFT JOIN stackreleases r ON r.id=s.currentstackreleaseid
LEFT JOIN LATERAL (SELECT platformid,stackid FROM stackswarmnamespacereservations n WHERE n.stackid=s.id AND applyingreleaseid IS NULL ORDER BY createdat LIMIT 1) n ON true
WHERE coalesce(n.platformid,s.healthappliedplatformid,r.platformid) IS NOT NULL
UNION ALL
SELECT s.id,s.name,s.platformid,20,s.controlstate='Processing',
       s.dockerserviceid IS NULL AND s.attemptedat IS NULL AND s.completedat IS NULL
FROM swarmservices s;

CREATE FUNCTION refresh_workload_security_check(workload uuid) RETURNS void LANGUAGE plpgsql AS $$
DECLARE target uuid;
BEGIN
    IF workload IS NULL THEN RETURN; END IF;
    INSERT INTO workloadsecuritychecks(id,platformid,deploymentid,stackid,swarmserviceid,dueat)
    SELECT id,platformid,CASE WHEN kind=1 THEN id END,CASE WHEN kind=2 THEN id END,
        CASE WHEN kind=20 THEN id END,now()+interval '3 seconds' FROM security_workloads WHERE id=workload
    ON CONFLICT(id) DO UPDATE SET platformid=excluded.platformid,generation=workloadsecuritychecks.generation+1,
        dueat=least(workloadsecuritychecks.dueat,excluded.dueat),attempt=NULL,continuation=NULL,outcome='Pending',
        findings=CASE WHEN workloadsecuritychecks.platformid=excluded.platformid THEN workloadsecuritychecks.findings ELSE '{}' END,
        completedat=CASE WHEN workloadsecuritychecks.platformid=excluded.platformid THEN workloadsecuritychecks.completedat END,
        observedat=CASE WHEN workloadsecuritychecks.platformid=excluded.platformid THEN workloadsecuritychecks.observedat END,
        validuntil=NULL,
        revision=CASE WHEN workloadsecuritychecks.platformid=excluded.platformid THEN workloadsecuritychecks.revision END,
        previouslybound=workloadsecuritychecks.previouslybound AND workloadsecuritychecks.platformid=excluded.platformid
    RETURNING platformid INTO target;
    IF target IS NOT NULL THEN
        PERFORM pg_notify('citadel_schedules','PlatformSecurity');
        PERFORM pg_notify('citadel_platform_findings',target::text);
    END IF;
END $$;

CREATE FUNCTION dirty_workload_security_check() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE old_owner uuid; new_owner uuid;
BEGIN
    IF TG_TABLE_NAME='containers' THEN
        IF TG_OP<>'INSERT' THEN old_owner:=coalesce(OLD.deploymentid,OLD.stackid); END IF;
        IF TG_OP<>'DELETE' THEN new_owner:=coalesce(NEW.deploymentid,NEW.stackid); END IF;
    ELSIF TG_TABLE_NAME IN ('stackswarmnamespacereservations','swarmserviceprojections','stackreleases') THEN
        IF TG_OP<>'INSERT' THEN old_owner:=OLD.stackid; END IF;
        IF TG_OP<>'DELETE' THEN new_owner:=NEW.stackid; END IF;
    ELSE new_owner:=NEW.id;
    END IF;
    IF old_owner IS DISTINCT FROM new_owner THEN PERFORM refresh_workload_security_check(old_owner); END IF;
    PERFORM refresh_workload_security_check(new_owner);
    IF TG_TABLE_NAME='containers' AND new_owner IS NOT NULL THEN
        UPDATE workloadsecuritychecks SET previouslybound=true WHERE id=new_owner AND NOT previouslybound;
    END IF;
    RETURN NULL;
END $$;

CREATE TRIGGER deployment_security_created AFTER INSERT ON deployments FOR EACH ROW EXECUTE FUNCTION dirty_workload_security_check();
CREATE TRIGGER deployment_security_changed AFTER UPDATE ON deployments FOR EACH ROW
WHEN ((OLD.platformid,OLD.controlstate,OLD.status) IS DISTINCT FROM (NEW.platformid,NEW.controlstate,NEW.status))
EXECUTE FUNCTION dirty_workload_security_check();
CREATE TRIGGER stack_security_created AFTER INSERT ON stacks FOR EACH ROW EXECUTE FUNCTION dirty_workload_security_check();
CREATE TRIGGER stack_security_changed AFTER UPDATE ON stacks
FOR EACH ROW WHEN ((OLD.currentstackreleaseid,OLD.healthappliedplatformid,OLD.lastappliedcontainers,OLD.controlstate) IS DISTINCT FROM
(NEW.currentstackreleaseid,NEW.healthappliedplatformid,NEW.lastappliedcontainers,NEW.controlstate))
EXECUTE FUNCTION dirty_workload_security_check();
CREATE TRIGGER stack_security_release AFTER INSERT ON stackreleases FOR EACH ROW EXECUTE FUNCTION dirty_workload_security_check();
CREATE TRIGGER stack_security_release_changed AFTER UPDATE ON stackreleases FOR EACH ROW
WHEN (OLD.platformid IS DISTINCT FROM NEW.platformid) EXECUTE FUNCTION dirty_workload_security_check();
CREATE TRIGGER stack_security_reserved AFTER INSERT OR DELETE OR UPDATE OF namespace,platformid,applyingreleaseid ON stackswarmnamespacereservations
FOR EACH ROW EXECUTE FUNCTION dirty_workload_security_check();
CREATE TRIGGER service_security_created AFTER INSERT ON swarmservices FOR EACH ROW EXECUTE FUNCTION dirty_workload_security_check();
CREATE TRIGGER service_security_changed AFTER UPDATE ON swarmservices FOR EACH ROW
WHEN ((OLD.dockerserviceid,OLD.dockerversionindex,OLD.observeddockerversion,OLD.controlstate) IS DISTINCT FROM
      (NEW.dockerserviceid,NEW.dockerversionindex,NEW.observeddockerversion,NEW.controlstate))
EXECUTE FUNCTION dirty_workload_security_check();
CREATE TRIGGER member_security_created AFTER INSERT OR DELETE ON containers FOR EACH ROW EXECUTE FUNCTION dirty_workload_security_check();
CREATE TRIGGER member_security_changed AFTER UPDATE ON containers FOR EACH ROW
WHEN ((OLD.mounts,OLD.controlstate,OLD.platformid,OLD.deploymentid,OLD.stackid,OLD.dockercontainerid,OLD.dockernodeid,OLD.composeservicename,OLD.projectionstalesince,OLD.issystem,OLD.isswarmtask)
IS DISTINCT FROM (NEW.mounts,NEW.controlstate,NEW.platformid,NEW.deploymentid,NEW.stackid,NEW.dockercontainerid,NEW.dockernodeid,NEW.composeservicename,NEW.projectionstalesince,NEW.issystem,NEW.isswarmtask))
EXECUTE FUNCTION dirty_workload_security_check();
CREATE TRIGGER swarm_member_security_created AFTER INSERT OR DELETE ON swarmserviceprojections FOR EACH ROW EXECUTE FUNCTION dirty_workload_security_check();
CREATE TRIGGER swarm_member_security_changed AFTER UPDATE ON swarmserviceprojections FOR EACH ROW
WHEN ((OLD.versionindex,OLD.stackid,OLD.isstale,OLD.ownership) IS DISTINCT FROM (NEW.versionindex,NEW.stackid,NEW.isstale,NEW.ownership))
EXECUTE FUNCTION dirty_workload_security_check();

CREATE FUNCTION dirty_platform_security_checks() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE workloadsecuritychecks SET generation=generation+1,attempt=NULL,continuation=NULL,outcome='Pending',dueat=least(dueat,now()+interval '3 seconds')
    WHERE platformid=CASE WHEN TG_TABLE_NAME='platforms' THEN NEW.id ELSE (to_jsonb(NEW)->>'platformid')::uuid END;
    PERFORM pg_notify('citadel_schedules','PlatformSecurity');
    PERFORM pg_notify('citadel_platform_findings',coalesce(to_jsonb(NEW)->>'platformid',NEW.id::text));
    RETURN NULL;
END $$;
CREATE TRIGGER platform_security_changed AFTER UPDATE ON platforms FOR EACH ROW
WHEN ((OLD.policyrevision,OLD.status,OLD.connectortype,OLD.address,OLD.clusterid,OLD.platformdescriptor::jsonb->'security',OLD.platformdescriptor->>'daemonId',OLD.platformdescriptor->>'nodeID') IS DISTINCT FROM
      (NEW.policyrevision,NEW.status,NEW.connectortype,NEW.address,NEW.clusterid,NEW.platformdescriptor::jsonb->'security',NEW.platformdescriptor->>'daemonId',NEW.platformdescriptor->>'nodeID'))
EXECUTE FUNCTION dirty_platform_security_checks();

CREATE TRIGGER edge_session_security_changed AFTER UPDATE ON edgeagentbindings FOR EACH ROW
WHEN ((OLD.lastconnectedatutc,OLD.revokedatutc,OLD.connectionstatus) IS DISTINCT FROM
      (NEW.lastconnectedatutc,NEW.revokedatutc,NEW.connectionstatus))
EXECUTE FUNCTION dirty_platform_security_checks();

INSERT INTO workloadsecuritychecks(id,platformid,deploymentid,stackid,swarmserviceid,dueat)
SELECT id,platformid,CASE WHEN kind=1 THEN id END,CASE WHEN kind=2 THEN id END,CASE WHEN kind=20 THEN id END,
    now()+make_interval(secs=>get_byte(uuid_send(platformid),15)%120) FROM security_workloads;

UPDATE workloadsecuritychecks c SET previouslybound=true
WHERE EXISTS(SELECT FROM containers r WHERE r.deploymentid=c.id AND r.platformid=c.platformid);

CREATE VIEW workload_security_deadlines AS
SELECT c.id,c.platformid,c.dueat FROM workloadsecuritychecks c
JOIN platforms p ON p.id=c.platformid
JOIN security_workloads w ON w.id=c.id AND w.platformid=c.platformid
WHERE p.status='Online' AND p.platformdescriptor->>'$type' IN ('Docker','DockerStandalone','DockerSwarm') AND p.workloadpolicy->>'mode'<>'Disabled'
AND NOT coalesce(w.draft,false) AND NOT coalesce(w.busy,false)
UNION ALL
SELECT w.id,w.platformid,now() FROM security_workloads w JOIN platforms p ON p.id=w.platformid
WHERE p.status='Online' AND p.platformdescriptor->>'$type' IN ('Docker','DockerStandalone','DockerSwarm') AND p.workloadpolicy->>'mode'<>'Disabled'
AND NOT coalesce(w.draft,false) AND NOT coalesce(w.busy,false)
AND NOT EXISTS(SELECT FROM workloadsecuritychecks c WHERE c.id=w.id AND c.platformid=w.platformid);

ALTER TABLE workloadsecuritychecks ADD COLUMN attemptissue text;

-- A projection can move between native and Stack ownership. Invalidate each
-- distinct previous and current owner before publishing the inventory change.
CREATE FUNCTION dirty_swarm_member_security_check() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE workload uuid;
BEGIN
    FOR workload IN
        SELECT DISTINCT id FROM unnest(ARRAY[OLD.stackid, OLD.swarmserviceid, NEW.stackid, NEW.swarmserviceid]) AS owners(id)
        WHERE id IS NOT NULL ORDER BY id
    LOOP
        PERFORM refresh_workload_security_check(workload);
    END LOOP;
    RETURN NULL;
END $$;

DROP TRIGGER swarm_member_security_created ON swarmserviceprojections;
DROP TRIGGER swarm_member_security_changed ON swarmserviceprojections;
CREATE TRIGGER swarm_member_security_created AFTER INSERT OR DELETE ON swarmserviceprojections
FOR EACH ROW EXECUTE FUNCTION dirty_swarm_member_security_check();
CREATE TRIGGER swarm_member_security_changed AFTER UPDATE ON swarmserviceprojections FOR EACH ROW
WHEN ((OLD.platformid,OLD.dockerserviceid,OLD.versionindex,OLD.stackid,OLD.swarmserviceid,OLD.isstale,OLD.ownership)
      IS DISTINCT FROM
      (NEW.platformid,NEW.dockerserviceid,NEW.versionindex,NEW.stackid,NEW.swarmserviceid,NEW.isstale,NEW.ownership))
EXECUTE FUNCTION dirty_swarm_member_security_check();

-- Recheck native Services whose last scan predated projection-based fencing.
UPDATE workloadsecuritychecks SET generation=generation+1,validuntil=NULL,attempt=NULL,continuation=NULL,
    outcome='Pending',dueat=least(dueat,now()+interval '3 seconds') WHERE swarmserviceid IS NOT NULL;

-- Unreleased approval records do not imply workload-wide permission.
UPDATE platforms SET policyrevision=policyrevision+1, policychangedat=now()
WHERE id IN (SELECT platformid FROM workloadlimitexceptions);
DROP TABLE workloadlimitexceptions;
ALTER TABLE platforms DROP COLUMN policyreviewkey;
ALTER TABLE workloadassessments DROP COLUMN hostrequests;
ALTER TABLE workloadsecuritychecks DROP COLUMN raisedlimits;

CREATE TABLE workloadsecurityoverrides (
    id uuid PRIMARY KEY,
    platformid uuid NOT NULL REFERENCES platforms ON DELETE CASCADE,
    deploymentid uuid UNIQUE REFERENCES deployments ON DELETE CASCADE,
    stackid uuid UNIQUE REFERENCES stacks ON DELETE CASCADE,
    swarmserviceid uuid UNIQUE REFERENCES swarmservices ON DELETE CASCADE,
    settings jsonb NOT NULL CHECK (jsonb_typeof(settings)='object' AND settings <> '{}'),
    CHECK (num_nonnulls(deploymentid, stackid, swarmserviceid)=1 AND id=coalesce(deploymentid,stackid,swarmserviceid))
);
CREATE INDEX ix_workloadsecurityoverrides_platform ON workloadsecurityoverrides(platformid);

-- Inventory and operation completion both invalidate the owner's scan. Queue
-- inventory invalidations at commit so an open inventory transaction does not
-- hold the scan row while Apply completes. Evidence changes and the generation
-- fence still become visible together.
DROP TRIGGER member_security_created ON containers;
DROP TRIGGER member_security_changed ON containers;
CREATE CONSTRAINT TRIGGER member_security_created AFTER INSERT OR DELETE ON containers
DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION dirty_workload_security_check();
CREATE CONSTRAINT TRIGGER member_security_changed AFTER UPDATE ON containers
DEFERRABLE INITIALLY DEFERRED FOR EACH ROW
WHEN ((OLD.mounts,OLD.controlstate,OLD.platformid,OLD.deploymentid,OLD.stackid,OLD.dockercontainerid,OLD.dockernodeid,OLD.composeservicename,OLD.projectionstalesince,OLD.issystem,OLD.isswarmtask)
IS DISTINCT FROM (NEW.mounts,NEW.controlstate,NEW.platformid,NEW.deploymentid,NEW.stackid,NEW.dockercontainerid,NEW.dockernodeid,NEW.composeservicename,NEW.projectionstalesince,NEW.issystem,NEW.isswarmtask))
EXECUTE FUNCTION dirty_workload_security_check();

-- Releases retain an immutable file set. Content never enters release JSON.
CREATE TABLE stackfilerevisions (
    stackid uuid NOT NULL REFERENCES stacks(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED,
    id uuid NOT NULL,
    kind text NOT NULL CHECK (kind IN ('Environment','Config')),
    encryptedcontent text NOT NULL,
    createdbyactorid uuid NOT NULL,
    createdat timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (stackid, id)
);
CREATE TABLE stackfilesets (
    stackid uuid NOT NULL REFERENCES stacks(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED,
    id uuid NOT NULL,
    files jsonb NOT NULL CHECK (jsonb_typeof(files)='array'),
    createdbyactorid uuid NOT NULL,
    createdat timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (stackid, id)
);
CREATE TABLE stackfileaudit (
    id uuid PRIMARY KEY,
    stackid uuid NOT NULL,
    filesetid uuid,
    actorid uuid NOT NULL,
    action text NOT NULL CHECK (action IN ('Save','Reveal','Download')),
    paths text[] NOT NULL,
    createdat timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE workloadconfigfiles (
    id uuid PRIMARY KEY,
    deploymentid uuid REFERENCES deployments(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED,
    swarmserviceid uuid REFERENCES swarmservices(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED,
    content text NOT NULL CHECK (octet_length(content)<=512000),
    CHECK (num_nonnulls(deploymentid,swarmserviceid)=1)
);
CREATE INDEX workloadconfigfiles_deployment ON workloadconfigfiles(deploymentid);
CREATE INDEX workloadconfigfiles_service ON workloadconfigfiles(swarmserviceid);

-- Only a successful full Apply acknowledges the desired attachment set.
ALTER TABLE stacks ADD COLUMN lastappliedfilesetid uuid;

-- Only an acknowledged Deployment Apply advances this metadata snapshot.
ALTER TABLE deployments ADD COLUMN lastappliedconfigfiles jsonb NOT NULL DEFAULT '[]'::jsonb;

-- Source choices belong to immutable revisions, never to public release summaries.
ALTER TABLE stackfilerevisions ADD COLUMN encryptedbindings text;
ALTER TABLE workloadconfigfiles ADD COLUMN bindings jsonb NOT NULL DEFAULT '[]'::jsonb
    CHECK (jsonb_typeof(bindings) = 'array');

-- A partial Apply can leave several sets live until the next full Apply.
ALTER TABLE stacks ADD COLUMN mixedfiles boolean NOT NULL DEFAULT false;

-- Retain the acknowledged Service metadata to rehash a Scale without
-- acknowledging unrelated edits. Unknown baselines stay unknown until Apply.
ALTER TABLE swarmservices ADD COLUMN lastappliedspec jsonb;
UPDATE swarmservices SET lastappliedspec=spec
WHERE lastapplieddesiredspechash=desiredspechash AND controlstate='Idle';

-- Older revisions have no claim history. Only new, never-claimed drafts
-- may be collected when superseded.
ALTER TABLE workloadconfigfiles ADD COLUMN claimed boolean NOT NULL DEFAULT true;
ALTER TABLE workloadconfigfiles ALTER COLUMN claimed SET DEFAULT false;
ALTER TABLE stackfilesets ADD COLUMN claimed boolean NOT NULL DEFAULT true;
ALTER TABLE stackfilesets ALTER COLUMN claimed SET DEFAULT false;

-- Keep the last full Apply independent of health snapshots, which expire on claim.
ALTER TABLE stacks ADD COLUMN lastappliedspec jsonb;
UPDATE stacks s SET lastappliedspec = COALESCE(s.healthappliedspec, r.spec)
FROM stackreleases r WHERE r.id=s.currentstackreleaseid AND r.status <> 'Created';

-- Use retained Apply history when available. Adopted workloads and installations
-- with pruned history start tracking configuration edits from the current spec.
ALTER TABLE deployments ADD COLUMN lastappliedspec jsonb;
UPDATE deployments d SET lastappliedspec = COALESCE((
    SELECT a.info::jsonb #> '{Deployment,Spec}' FROM activityevents a
    WHERE a.resourceid=d.id AND a.eventtype='DeploymentApplied'
      AND a.status IN ('Success','Warning')
    ORDER BY a.createdat DESC, a.id DESC LIMIT 1
), d.spec) WHERE d.status <> 'Created';

-- The initial backfill can copy a rejected release after an Apply
-- claim cleared health evidence. Keep independent full-Apply baselines.
-- Without matching successful history, leave the baseline unknown.
UPDATE stacks s SET lastappliedspec = (
    SELECT previous.spec
    FROM stackreleases previous
    WHERE previous.stackid = s.id AND previous.platformid = current_release.platformid
      AND previous.status = 'Healthy'
      AND previous.spec->>'FileSetId' IS NOT DISTINCT FROM s.lastappliedfilesetid::text
      AND (s.lastappliedgitcommitsha IS NULL OR
           previous.source->>'ResolvedCommitSha' = s.lastappliedgitcommitsha)
    ORDER BY previous.createdat DESC, previous.id DESC
    LIMIT 1
)
FROM stackreleases current_release
WHERE current_release.id = s.currentstackreleaseid
  AND current_release.status IN ('Applying', 'Failed', 'TimedOut')
  AND s.healthappliedspec IS NULL
  AND s.lastappliedspec = current_release.spec;

-- A rejected retry reuses the successful release row. Restore the baseline
-- only when the latest successful operation proves it was applied.
UPDATE stacks s SET lastappliedspec = r.spec
FROM stackreleases r
JOIN platforms p ON p.id = r.platformid
CROSS JOIN LATERAL (
    SELECT a.platformid, a.eventtype, a.createdbyactorid,
           CASE WHEN pg_input_is_valid(a.info, 'jsonb') THEN
               a.info::jsonb -> (CASE WHEN a.eventtype = 'StackRollback' THEN 'NewStack' ELSE 'Stack' END)
                             -> 'StackRelease'
           END AS snapshot
    FROM activityevents a
    WHERE a.resourceid = r.stackid AND a.resourcetype = 'Stack'
      AND a.eventtype IN ('StackApplied', 'StackRollback')
      AND a.status IN ('Success', 'Warning')
    ORDER BY a.createdat DESC, a.id DESC
    LIMIT 1
) history
WHERE r.id = s.currentstackreleaseid AND r.stackid = s.id
  AND r.status IN ('Applying', 'Failed', 'TimedOut')
  AND s.healthappliedspec IS NULL AND s.lastappliedspec IS DISTINCT FROM r.spec
  AND history.platformid = r.platformid
  AND history.snapshot->>'PlatformId' = r.platformid::text
  AND history.snapshot->>'Version' = r.version
  AND history.snapshot->'Spec' = r.spec
  AND r.spec->>'FileSetId' IS NOT DISTINCT FROM s.lastappliedfilesetid::text
  AND (s.lastappliedgitcommitsha IS NULL OR
       r.source->>'ResolvedCommitSha' = s.lastappliedgitcommitsha)
  -- Service-only Applies share the StackApplied event. Only the Standalone
  -- image and build workers request them, both as the system actor.
  AND (history.eventtype = 'StackRollback'
       OR p.platformdescriptor->>'$type' = 'DockerSwarm'
       OR history.createdbyactorid <> '00000000-0000-0000-0000-000000000001'
       OR (r.spec->>'UpdateBehavior' IN ('Disabled', 'Notify', 'StackAutoDeploy')
           AND r.spec->'BuildImageBindings' = '[]'::jsonb));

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
