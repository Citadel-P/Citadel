  AND ($2 OR NOT EXISTS (
    SELECT FROM (VALUES ($3::integer,t.stackid),($4::integer,t.policyid),($5::integer,t.sourceid)
        UNION ALL SELECT $5::integer,(node->>'scriptId')::uuid FROM jsonb_array_elements(t.nodes) node WHERE node->>'kind'='Script'
        UNION ALL SELECT $6::integer,(node->>'deploymentId')::uuid FROM jsonb_array_elements(t.nodes) node WHERE node->>'kind'='Deployment') target(kind,id)
    -- Group the two grant paths so PostgreSQL can hash the actor's grants
    -- once across rows, while retaining indexed probes for small reads.
    WHERE target.id IS NOT NULL AND (
        EXISTS (
            SELECT FROM resourceaccesses r JOIN actor_scope s ON r.actorid=s.actorid
            WHERE r.resourcetype=target.kind AND r.resourceid=target.id AND r.permissionlevel IN (1,2,4)
        ) OR EXISTS (
            SELECT FROM actorroles ar JOIN actor_scope s ON ar.actorid=s.actorid
            JOIN permissions r ON ar.roleid=r.roleid WHERE r.resourcetype=target.kind AND r.permissionlevel IN (1,2,4)
        )
    ) IS NOT TRUE
))
