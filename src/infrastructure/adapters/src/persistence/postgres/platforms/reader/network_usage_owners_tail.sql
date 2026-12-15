,s.controlstate
    FROM swarmservices s
    LEFT JOIN swarmserviceprojections projection ON projection.platformid=s.platformid AND projection.dockerserviceid=s.dockerserviceid
    WHERE s.platformid=$3
), scoped_workloads AS (
    SELECT w.*, ($2
       OR w.kind IN (SELECT kind FROM readable_types)
       OR (w.kind, w.id) IN (SELECT kind, resourceid FROM readable_resources)) AS visible
    FROM workloads w
), authorized AS (
    SELECT * FROM scoped_workloads WHERE visible
)
