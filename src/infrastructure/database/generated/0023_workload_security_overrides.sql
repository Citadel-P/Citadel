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
