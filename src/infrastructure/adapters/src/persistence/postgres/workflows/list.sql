SELECT w.* FROM workflowruns w
LEFT JOIN stacks st ON st.id=w.stackid
LEFT JOIN backuppolicies bp ON bp.id=w.policyid AND bp.archivedat IS NULL
CROSS JOIN LATERAL (SELECT w.stackid,w.policyid,w.plan->'definition'->'nodes' AS nodes, (w.plan->'definition'->'event'->>'scriptId')::uuid AS sourceid) t
WHERE w.actorid=$1 AND EXISTS (SELECT FROM enabled_actor)
  AND (w.stackid IS NULL OR (st.id IS NOT NULL AND bp.id IS NOT NULL))
