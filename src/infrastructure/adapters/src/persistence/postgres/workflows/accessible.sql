    -- Group the two grant paths so PostgreSQL can hash the actor's grants
    -- once across rows, while retaining indexed probes for small reads.
    AND (
        EXISTS (
            SELECT FROM resourceaccesses r JOIN actor_scope s ON r.actorid=s.actorid
            WHERE r.resourcetype=target.resourcetype AND r.resourceid=target.resourceid AND r.permissionlevel IN (1,2,4)
        ) OR EXISTS (
            SELECT FROM actorroles ar JOIN actor_scope s ON ar.actorid=s.actorid
            JOIN permissions r ON ar.roleid=r.roleid WHERE r.resourcetype=target.resourcetype AND r.permissionlevel IN (1,2,4)
        )
    ) IS NOT TRUE
