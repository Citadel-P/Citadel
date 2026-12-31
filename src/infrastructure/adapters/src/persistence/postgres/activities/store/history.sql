-- Only the summary fields needed by History cross the feature boundary.
, grants AS (
    SELECT p.resourcetype, NULL::uuid AS resourceid
    FROM actor_scope s JOIN actorroles a ON a.actorid=s.actorid
    JOIN permissions p ON p.roleid=a.roleid WHERE p.permissionlevel & 7 <> 0
    UNION
    SELECT r.resourcetype,r.resourceid FROM actor_scope s JOIN resourceaccesses r ON r.actorid=s.actorid
    WHERE r.permissionlevel & 7 <> 0
), attempts(id,kind,resourcetype,resourceid,name,platformid,status,origin,startedat,finishedat,activityid,permission,actorid) AS (
    SELECT id,kind,CASE kind WHEN 'Rollback' THEN 'Stack' WHEN 'Pull' THEN 'Platform' ELSE kind END,
           targetid,name,platformid,outcome,NULL::text,startedat,finishedat,activityid,NULL::integer,actorid
    FROM receipts
    UNION ALL
    SELECT id::text,'Script','Script',scriptid,scriptname,NULL,status,trigger,coalesce(startedat,queuedat),finishedat,NULL,13,triggeredbyactorid
    FROM scriptruns
    UNION ALL
    SELECT id::text,'Build','Build',buildprojectid,projectnamesnapshot,NULL,status,trigger,coalesce(startedat,queuedat),completedat,NULL,18,triggeredbyactorid
    FROM buildruns
    UNION ALL
    SELECT id::text,'Backup','BackupPolicy',backuppolicyid,policynamesnapshot,NULL,status,trigger,coalesce(startedat,queuedat),completedat,NULL,16,triggeredbyactorid
    FROM backupruns
    UNION ALL
    SELECT r.id::text,'Restore','BackupPolicy',b.backuppolicyid,b.policynamesnapshot,r.targetplatformid,r.status,
           NULL,coalesce(r.startedat,r.queuedat),r.completedat,NULL,16,r.triggeredbyactorid
    FROM backuprestoreruns r JOIN backupruns b ON b.id=r.backuprunid
    UNION ALL
    SELECT id::text,'Copy',kind,sourceid,name,platformid,status,NULL,createdat,
           CASE WHEN status IN ('Succeeded','Failed','Cancelled','Cleaned') THEN updatedat END,NULL,
           CASE kind WHEN 'Deployment' THEN 1 WHEN 'Stack' THEN 2 ELSE 20 END,actorid
    FROM resourcecopies WHERE actorid=$1
    UNION ALL
    -- Swarm records an action result, not a stream receipt or a rollout duration.
    SELECT id::text,'SwarmService',resourcetype,resourceid,resourcename,platformid,
           CASE status WHEN 'Failure' THEN 'Failed' WHEN 'Success' THEN 'Succeeded' ELSE status END,
           NULL,createdat,NULL,id,20,createdbyactorid
    FROM activityevents WHERE resourcetype='SwarmService' AND resourceid IS NOT NULL
      AND eventtype IN ('SwarmServiceApplied','SwarmServiceScaled','SwarmServiceForceUpdated','SwarmServiceOperationFailed')
), visible AS (
    SELECT a.*,p.name AS platformname
    FROM attempts a CROSS JOIN enabled_actor
    LEFT JOIN platforms p ON p.id=a.platformid AND ($2 OR EXISTS (
        SELECT FROM grants g WHERE g.resourcetype=0 AND (g.resourceid IS NULL OR g.resourceid=p.id)
    ))
    WHERE (a.permission IS NULL OR $2 OR EXISTS (
        SELECT FROM grants g WHERE g.resourcetype=a.permission AND (g.resourceid IS NULL OR g.resourceid=a.resourceid)
    ))
    AND ($3::text IS NULL OR a.id=$3)
    AND ($4::text IS NULL OR a.resourcetype=$4)
    AND ($5::uuid IS NULL OR a.resourceid=$5)
    AND ($6::uuid IS NULL OR p.id=$6)
    AND ($7::text IS NULL OR a.kind=$7)
    AND ($8::text IS NULL OR $8=CASE
        WHEN a.status IN ('Failed','TimedOut','Rejected','Interrupted') THEN 'Failed'
        WHEN a.status IN ('SucceededWithWarnings','Warning') THEN 'Warning'
        WHEN a.status='Cleaned' THEN 'Succeeded'
        WHEN a.status IN ('Queued','Succeeded','Cancelled','Unconfirmed') THEN a.status
        ELSE 'Running' END)
    AND ($9::timestamptz IS NULL OR a.startedat >= $9)
    AND ($10::timestamptz IS NULL OR a.startedat < $10)
    AND ($11::uuid IS NULL OR a.activityid=$11)
)
-- Resolve display names only for the authorized page. Pull and Copy names
-- identify the image and destination, not the resource used for navigation.
SELECT counts.total, page.*,
       CASE page.kind
           WHEN 'Pull' THEN page.platformname
           WHEN 'Copy' THEN (SELECT plan #>> '{source,name}' FROM resourcecopies
                             WHERE id=page.id::uuid AND actorid=$1)
           ELSE page.name
       END AS resource_name,
       actor.type AS actor_type,
       COALESCE(actor_user.name, service_account.name,
                CASE WHEN actor.type='System' THEN 'System' END) AS actor_name
FROM (SELECT count(*) AS total FROM visible) counts
LEFT JOIN (SELECT * FROM visible ORDER BY startedat DESC,kind,id LIMIT $12 OFFSET $13) page ON true
LEFT JOIN actors actor ON actor.id=page.actorid
LEFT JOIN users actor_user ON actor_user.actorid=actor.id
LEFT JOIN serviceaccounts service_account ON service_account.actorid=actor.id
ORDER BY page.startedat DESC,page.kind,page.id
