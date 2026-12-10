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
