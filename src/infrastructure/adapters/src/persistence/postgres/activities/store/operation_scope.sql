    FROM operationreceipts o JOIN enabled_actor e ON e.id=o.actorid
    JOIN platforms p ON p.id=o.platformid
    LEFT JOIN deployments d ON d.id=o.targetid AND o.kind='Deployment'
    LEFT JOIN stacks st ON st.id=o.targetid AND o.kind IN ('Stack','Rollback')
    CROSS JOIN LATERAL (VALUES (CASE o.kind WHEN 'Pull' THEN 0 WHEN 'Deployment' THEN 1 ELSE 2 END)) t(resourcekind)
    WHERE ($3::text IS NULL OR o.id=$3) AND (o.kind='Pull' OR d.id IS NOT NULL OR st.id IS NOT NULL)
    AND ($2 OR EXISTS (
        SELECT FROM resourceaccesses r JOIN actor_scope s ON r.actorid=s.actorid
        WHERE r.resourcetype=t.resourcekind AND r.resourceid=o.targetid AND r.permissionlevel & 7 <> 0
    ) OR EXISTS (
        SELECT FROM actorroles ar JOIN actor_scope s ON ar.actorid=s.actorid
        JOIN permissions r ON ar.roleid=r.roleid WHERE r.resourcetype=t.resourcekind AND r.permissionlevel & 7 <> 0
    ))
