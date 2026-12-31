SELECT w.* FROM workflowruns w JOIN enabled_actor e ON e.id=w.actorid
JOIN stacks st ON st.id=w.stackid
JOIN backuppolicies bp ON bp.id=w.policyid AND bp.archivedat IS NULL
CROSS JOIN LATERAL (SELECT w.stackid,w.policyid,w.plan->'definition'->'nodes' AS nodes) t
WHERE ($5::uuid IS NULL OR w.id=$5)
  AND ($8::uuid IS NULL OR (w.stackid=$8 AND w.finishedat IS NULL))
