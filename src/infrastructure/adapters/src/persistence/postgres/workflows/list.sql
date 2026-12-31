SELECT w.* FROM workflowruns w JOIN enabled_actor e ON e.id=w.actorid
JOIN stacks st ON st.id=w.stackid
JOIN backuppolicies bp ON bp.id=w.policyid AND bp.archivedat IS NULL
WHERE ($5::uuid IS NULL OR w.id=$5)
  AND ($6::uuid IS NULL OR (w.stackid=$6 AND w.finishedat IS NULL))
  AND ($2 OR NOT EXISTS (
    SELECT FROM (VALUES ($3::integer,w.stackid),($4,w.policyid)) target(kind,id)
    WHERE NOT EXISTS (
        SELECT FROM resourceaccesses r JOIN actor_scope s ON r.actorid=s.actorid
        WHERE r.resourcetype=target.kind AND r.resourceid=target.id AND r.permissionlevel IN (1,2,4)
    ) AND NOT EXISTS (
        SELECT FROM actorroles ar JOIN actor_scope s ON ar.actorid=s.actorid
        JOIN permissions r ON ar.roleid=r.roleid WHERE r.resourcetype=target.kind AND r.permissionlevel IN (1,2,4)
    )
))
ORDER BY w.finishedat IS NULL DESC, w.startedat DESC, w.id DESC LIMIT 100
