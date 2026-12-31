SELECT w.* FROM workflowruns w JOIN enabled_actor e ON e.id=w.actorid
LEFT JOIN stacks st ON st.id=w.stackid
LEFT JOIN backuppolicies bp ON bp.id=w.policyid AND bp.archivedat IS NULL
CROSS JOIN LATERAL (SELECT w.stackid,w.policyid,w.plan->'definition'->'nodes' AS nodes) t
WHERE (w.stackid IS NULL OR (st.id IS NOT NULL AND bp.id IS NOT NULL))
  AND ($5::uuid IS NULL OR w.id=$5)
  AND ($8::uuid IS NULL OR (w.stackid=$8 AND w.finishedat IS NULL))
