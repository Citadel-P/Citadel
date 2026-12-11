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
