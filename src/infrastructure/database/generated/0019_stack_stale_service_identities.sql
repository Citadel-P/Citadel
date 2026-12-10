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
