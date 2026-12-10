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
