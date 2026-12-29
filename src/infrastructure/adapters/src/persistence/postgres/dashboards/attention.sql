, policies AS MATERIALIZED (
    SELECT id,workloadpolicy->>'mode' AS mode,status,policyrevision FROM platforms
), workload_owners AS NOT MATERIALIZED (
    SELECT kind,id,permission FROM owners WHERE kind IN ('Deployment','Stack','SwarmService')
), eligible AS NOT MATERIALIZED (
    SELECT o.kind,o.id AS owner_id,w.platformid AS owner_platform,w.busy,p.mode,p.status,p.policyrevision
    FROM workload_owners o
    -- Look up only the authorized owner. Keep the Stack reservation lookup inside
    -- this single-row branch so it cannot expand every Stack for each owner.
    JOIN LATERAL (
        SELECT platformid,busy FROM security_workloads
        WHERE kind=o.permission AND id=o.id AND NOT coalesce(draft,false)
        LIMIT 1
    ) w ON true
    JOIN policies p ON p.id=w.platformid
), security_scope AS (
    -- Platform owners alone determine coverage and configuration when
    -- every platform is in scope and all have disabled checks.
    SELECT EXISTS (
        SELECT FROM policies p WHERE p.mode IS DISTINCT FROM 'Disabled'
           OR p.id NOT IN (SELECT id FROM owners WHERE kind='Platform')
    ) AS needed,
    -- A workload-only filter still needs the owning Platforms when all policies
    -- are disabled. Keep the per-owner path so it skips assessment reads.
    EXISTS (SELECT FROM workload_owners OFFSET 32)
        AND EXISTS (SELECT FROM policies WHERE mode IS DISTINCT FROM 'Disabled') AS bulk
), observations AS NOT MATERIALIZED (
    SELECT id,platformid,outcome,revision,generation,acknowledged,validuntil,
           completedat,observedat,lastattemptat,cardinality(findings)>0 AS has_findings
    FROM workloadsecuritychecks
), security_checks AS (
    SELECT w.kind,w.owner_id AS id,w.owner_platform AS platformid,
        CASE WHEN w.mode='Disabled' THEN 'Disabled'
             WHEN w.status<>'Online' THEN 'Offline'
             WHEN NOT coalesce(w.busy,false) AND w.outcome='Complete' AND w.revision=w.policyrevision
                  AND w.generation=w.acknowledged AND w.validuntil>now() THEN 'Current'
             WHEN w.outcome='Unverified' THEN 'Unverified'
             WHEN w.completedat IS NOT NULL THEN 'Stale' ELSE 'Pending' END AS state,
        w.validuntil,w.observedat,w.lastattemptat,w.has_findings
    FROM (
        -- Allow a bulk join when most of the fleet is visible.
        SELECT w.*,c.*
        FROM eligible w
        LEFT JOIN observations c ON c.platformid=w.owner_platform AND c.id=w.owner_id
        WHERE (SELECT needed AND bulk FROM security_scope)
        UNION ALL
        -- Avoid hashing the entire fleet for narrow scopes or disabled policies.
        SELECT w.*,c.*
        FROM eligible w
        LEFT JOIN LATERAL (
            SELECT * FROM observations
            WHERE id=w.owner_id AND platformid=w.owner_platform AND w.mode IS DISTINCT FROM 'Disabled'
            LIMIT 1
        ) c ON true
        WHERE (SELECT needed AND NOT bulk FROM security_scope)
    ) w
), security_platforms AS (
    SELECT p.id,p.mode='Disabled' AS disabled
    FROM policies p WHERE p.id IN (
        SELECT platformid FROM security_checks UNION SELECT id FROM owners WHERE kind='Platform'
    )
), host_reports AS (
    -- The connector owns the manager result even when a node projection exists for it.
    SELECT p.id, coalesce(p.platformdescriptor->>'nodeID','') AS node_id,
        (p.platformdescriptor->'hostUpdates')::jsonb AS report, NULL::timestamptz AS heartbeat_expiry,
        (p.platformdescriptor->>'$type' IS DISTINCT FROM 'DockerSwarm' OR EXISTS (
          SELECT FROM swarmnodeprojections n WHERE n.platformid=p.id
          AND n.dockernodeid=p.platformdescriptor->>'nodeID' AND NOT n.isstale)) AS reachable
    FROM owners o JOIN platforms p ON p.id=o.id
    WHERE o.kind='Platform' AND o.state='Online'
      AND (p.platformdescriptor->>'$type' IN ('Docker','DockerSwarm') OR p.platformdescriptor->>'hostUpdates' IS NOT NULL)
    UNION ALL
    -- Missing or expired worker reports are monitoring gaps, never current findings.
    SELECT p.id, n.dockernodeid, r.hostupdates, b.lastheartbeatatutc + interval '2 minutes',
           NOT n.isstale AND b.connectionstatus='Connected' AND b.protocolversion=$9
           AND b.lastheartbeatatutc>now()-interval '2 minutes'
           AND NOT r.isstale AND r.lastsuccessfulreconciliationat IS NOT NULL
    FROM owners o JOIN platforms p ON p.id=o.id
    JOIN swarmnodeprojections n ON n.platformid=p.id
    LEFT JOIN swarmnoderuntimeprojectionstates r ON r.platformid=n.platformid AND r.dockernodeid=n.dockernodeid
    LEFT JOIN edgeagentbindings b ON b.resourcetype='Platform' AND b.resourceid=p.id
        AND b.platformid=p.id AND b.dockernodeid=n.dockernodeid AND b.revokedatutc IS NULL
    WHERE o.kind='Platform' AND o.state='Online' AND p.platformdescriptor->>'$type'='DockerSwarm'
      AND n.dockernodeid<>p.platformdescriptor->>'nodeID'
), host_checks AS (
    SELECT id, (report->>'securityCount')::bigint AS pending, (report->>'queriedAt')::timestamptz AS checked,
        least(heartbeat_expiry,least((report->>'queriedAt')::timestamptz,(report->>'refreshedAt')::timestamptz) + interval '6 hours') AS expires,
        heartbeat_expiry, (report->>'checking')::boolean AS checking,
        CASE WHEN reachable IS NOT TRUE THEN 'Swarm node unavailable'
             -- PackageKit may publish an empty snapshot while its first query runs.
             -- Keep explicit failures and a lost connection after success as warnings.
             WHEN report->>'queriedAt' IS NULL AND (report->>'unavailable')::boolean IS NOT TRUE AND NOT EXISTS (
                 SELECT FROM hostupdatealertstates h WHERE h.platformid=host_reports.id AND h.nodeid=host_reports.node_id
             ) THEN 'No host check recorded'
             WHEN (report->>'unavailable')::boolean IS NOT FALSE OR report->>'queriedAt' IS NULL
               OR report->>'refreshedAt' IS NULL THEN 'Host checks unavailable'
             WHEN least((report->>'queriedAt')::timestamptz,(report->>'refreshedAt')::timestamptz)<=now()-interval '6 hours'
               THEN 'Host checks stale'
             WHEN report->>'securityCount' IS NULL THEN 'Host security count unknown'
        END AS gap
    FROM host_reports
), host_security AS (
    SELECT id,sum(pending) AS pending,min(checked) AS checked,min(expires) AS expires
    FROM host_checks WHERE gap IS NULL AND NOT checking AND pending>0 GROUP BY id
), host_coverage AS (
    SELECT NOT EXISTS (SELECT FROM owners WHERE kind='Platform' AND state='Offline')
           AND NOT EXISTS (SELECT FROM host_checks WHERE gap IS NOT NULL OR checking IS NOT FALSE) AS complete,
           min(expires) AS valid_until
    FROM host_checks
), schedules AS (
    SELECT id,due,due+interval '1 minute' AS expires
    FROM unnest($10::uuid[], $11::timestamptz[]) AS schedule(id,due)
), coverage AS (
    SELECT CASE
        WHEN count(*)=0 AND (SELECT bool_and(disabled) FROM security_platforms) THEN 'Disabled'
        WHEN NOT (SELECT complete FROM host_coverage) THEN 'Incomplete'
        WHEN count(*)=0 THEN 'NoWorkloads'
        WHEN bool_and(state='Pending') THEN 'Pending'
        WHEN bool_and(state='Current') THEN 'Checked'
        ELSE 'Incomplete' END AS state,
        -- A clean result lasts only as long as every contributing check. An
        -- incomplete assessment still expires its outstanding findings.
        CASE WHEN bool_and(state='Current') AND (SELECT complete FROM host_coverage)
             THEN least(min(validuntil),(SELECT valid_until FROM host_coverage))
             ELSE least(min(validuntil) FILTER (WHERE state='Current' AND has_findings),
                        (SELECT min(expires) FROM host_security))
        END AS valid_until
    FROM security_checks WHERE state<>'Disabled'
), attention_deadline AS (
    -- Coverage changes even when a clean check expires outside the current page.
    SELECT least(
        (SELECT min(validuntil) FROM security_checks WHERE state='Current'),
        -- A fresh report without a security count can itself become stale.
        (SELECT min(expires) FROM host_checks WHERE expires>now()
            AND (gap IS NULL OR gap='Host security count unknown')),
        (SELECT min(heartbeat_expiry) FROM host_checks WHERE heartbeat_expiry>now()),
        (SELECT min(expires) FROM schedules WHERE expires>now())
    ) AS valid_until
), configurable AS (
    SELECT p.id FROM security_platforms p WHERE (SELECT state FROM coverage)='Disabled' AND (
        $2 OR (SELECT max(level)>=2 AND (bit_or(specifics) & $8::integer)<>0 FROM (
            SELECT g.permissionlevel,g.specificpermissions FROM actor_scope a JOIN actorroles ar USING(actorid)
            JOIN permissions g ON g.roleid=ar.roleid WHERE g.resourcetype=$7
            UNION ALL
            SELECT g.permissionlevel,g.specificpermissions FROM actor_scope a JOIN resourceaccesses g USING(actorid)
            WHERE g.resourcetype=$7 AND g.resourceid=p.id
        ) grants(level,specifics))
    )
), reasons(kind,id,priority,rank,code,target,at,evidence,current,image,service,image_details) AS (
    SELECT kind,id,CASE WHEN state='Degraded' THEN 1 ELSE 0 END,
           CASE state WHEN 'Offline' THEN 0 WHEN 'Failed' THEN 1 ELSE 4 END,state,NULL::uuid,NULL::timestamptz,NULL::text,NULL::text,NULL::text,NULL::text,NULL::jsonb
    FROM owners WHERE (kind='Platform' AND state='Offline') OR (kind IN ('Deployment','Stack','SwarmService') AND state IN ('Failed','Degraded'))
    UNION ALL
    SELECT kind,id,CASE severity WHEN 'Critical' THEN 0 ELSE 1 END,2,severity||' alert',target,createdat,type,NULL,NULL,NULL,NULL
    FROM events WHERE severity IN ('Critical','Warning') AND type NOT IN ('DeploymentImageUpdateAvailable','StackImageUpdateAvailable','StackGitUpdateAvailable')
    UNION ALL
    SELECT o.kind,o.id,1,3,'Backup '||r.status,r.id,r.completedat,NULL,NULL,NULL,NULL,NULL FROM owners o JOIN backuppolicies p ON p.id=o.id AND o.kind='BackupPolicy' AND p.enabled
    CROSS JOIN LATERAL (SELECT id,status,completedat FROM backupruns WHERE backuppolicyid=p.id AND completedat IS NOT NULL AND status<>'Cancelled' ORDER BY completedat DESC,id DESC LIMIT 1) r
    WHERE r.status IN ('Failed','TimedOut','Rejected','Interrupted','SucceededWithWarnings')
    UNION ALL
    SELECT 'BackupPolicy',id,1,4,'Backup overdue',NULL,due,NULL,NULL,NULL,NULL,NULL
    FROM schedules WHERE expires<=now()
    UNION ALL
    -- Priority 6 is reserved for setup reminders. A tag filter must not
    -- make a configured instance look empty. These owners already require
    -- global backup policy visibility and complete inventory.
    SELECT kind,id,CASE WHEN configured THEN 4 ELSE 6 END,0,
           CASE WHEN configured THEN 'Unprotected storage' ELSE 'No backup policies' END,NULL,NULL,NULL,NULL,NULL,NULL,NULL
    FROM workload_owners CROSS JOIN (
        SELECT EXISTS (SELECT FROM backuppolicies WHERE archivedat IS NULL) AS configured
    ) backup_setup
    WHERE (kind='Deployment' AND id=ANY($12::uuid[]))
        OR (kind='Stack' AND id=ANY($13::uuid[]))
        OR (kind='SwarmService' AND id=ANY($14::uuid[]))
    UNION ALL
    SELECT 'Platform',id,CASE WHEN gap='No host check recorded' THEN 6 ELSE 5 END,0,gap,NULL,checked,NULL,NULL,NULL,NULL,NULL
    FROM host_checks WHERE gap IS NOT NULL
    UNION ALL
    SELECT kind,id,5,1,'Security check '||lower(state),NULL,observedat,NULL,NULL,NULL,NULL,NULL
    FROM security_checks WHERE state IN ('Pending','Stale')
        -- Show a single outage when its platform is also in the visible scope.
        OR (state='Offline' AND platformid NOT IN (SELECT id FROM owners WHERE kind='Platform'))
    UNION ALL
    SELECT 'Platform',id,2,0,'Host security updates',NULL,checked,pending::text,NULL,NULL,NULL,NULL
    FROM host_security
    UNION ALL
    SELECT kind,id,CASE WHEN state='Current' THEN 2 ELSE 5 END,CASE WHEN state='Current' THEN 0 ELSE 1 END,
           CASE WHEN state='Current' THEN 'Policy findings' ELSE 'Security check unverified' END,NULL,
           CASE WHEN state='Current' THEN observedat ELSE lastattemptat END,NULL,NULL,NULL,NULL,NULL
    FROM security_checks WHERE (state='Current' AND has_findings) OR state='Unverified'
    UNION ALL
    SELECT o.kind,o.id,3,5,'Image update',NULL,o.checked,o.digest,coalesce(d.autoupdatestate_currentdigest,sv.autoupdatestate_currentdigest),
           coalesce(d.spec->'Image'->>'ImageTag',d.spec->'Image'->>'ImageId',sv.spec->'Image'->>'ImageTag'),NULL,
           coalesce(d.autoupdatestate_imagedetails,sv.autoupdatestate_imagedetails)
    FROM owners o
    LEFT JOIN deployments d ON o.kind='Deployment' AND d.id=o.id
    LEFT JOIN swarmservices sv ON o.kind='SwarmService' AND sv.id=o.id
    WHERE o.digest IS NOT NULL
    UNION ALL
    SELECT o.kind,o.id,3,5,'New Git commit',NULL,CASE WHEN pg_input_is_valid(g->>'LastCheckedAt','timestamptz') THEN (g->>'LastCheckedAt')::timestamptz END,g->>'RemoteCommitSha',g->>'CurrentCommitSha',NULL,NULL,NULL
    FROM owners o JOIN stacks s ON s.id=o.id AND o.kind='Stack' JOIN stackreleases r ON r.id=s.currentstackreleaseid
    CROSS JOIN LATERAL (SELECT s.stackupdatestate->'RecreateStackOnNewCommitState' AS g) u
    WHERE s.stacksource='Git' AND r.source->>'SourceType'='Git' AND pg_input_is_valid(r.spec->>'GitRepoId','uuid') AND translate(lower(r.source->>'GitRepositoryId'),'{}-','')=translate(lower(r.spec->>'GitRepoId'),'{}-','') AND r.source->>'Branch'=r.spec->>'Branch'
    AND COALESCE(btrim(r.spec->>'CommitSha'),'')=''
    AND nullif(g->>'CurrentCommitSha','')=r.source->>'ResolvedCommitSha' AND nullif(g->>'RemoteCommitSha','')<>g->>'CurrentCommitSha'
    UNION ALL
    SELECT o.kind,o.id,3,5,'Image update',NULL,(i->>'LastCheckedAt')::timestamptz,i->>'RemoteDigest',i->>'CurrentDigest',i->>'ImageName',i->>'ServiceName',(i->'ImageDetails')::jsonb
    FROM owners o JOIN stacks s ON s.id=o.id AND o.kind='Stack' JOIN stackreleases r ON r.id=s.currentstackreleaseid
    CROSS JOIN LATERAL json_array_elements(CASE WHEN json_typeof(s.stackupdatestate->'RecreateStackOnNewImageState'->'AutoUpdateStates')='array' THEN s.stackupdatestate->'RecreateStackOnNewImageState'->'AutoUpdateStates' ELSE '[]'::json END) i
    WHERE CASE WHEN pg_input_is_valid(i->>'LastCheckedAt','timestamptz') THEN (i->>'LastCheckedAt')::timestamptz >= r.createdat ELSE false END AND i->>'UpdateAvailable'='true' AND nullif(i->>'CurrentDigest','')<>nullif(i->>'RemoteDigest','')
), first_reason AS (
    SELECT DISTINCT ON (kind,id) kind,id,priority,rank,at FROM reasons ORDER BY kind,id,priority,rank,at NULLS LAST,target
), classified AS (
    SELECT kind,id,bool_or(priority<2) AS problem,bool_or(priority=2) AS security,bool_or(priority=3) AS update,
        bool_or(priority=4 OR code LIKE 'Backup %' OR code='No backup policies') AS backup,
        bool_or(priority IN (2,5) OR code='No host check recorded') AS security_member
    FROM reasons GROUP BY kind,id
), page AS (
    -- Keep confirmed findings ahead of gaps on every Security page, even
    -- when an unrelated problem is a resource's highest priority reason.
    SELECT f.kind,f.id,CASE WHEN $4='Security' AND c.security THEN -1 ELSE f.priority END AS priority,f.rank,f.at
    FROM first_reason f JOIN classified c USING(kind,id)
    WHERE $4='All' OR ($4='Problems' AND c.problem) OR ($4='Security' AND c.security_member)
       OR ($4='Updates' AND c.update) OR ($4='Backups' AND c.backup)
    ORDER BY priority,rank,at NULLS LAST,kind,id LIMIT $5 OFFSET $6
), preview_reasons AS (
    SELECT DISTINCT ON (r.kind,r.id,r.code,r.service,r.image) r.*,
        p.priority AS page_priority,p.rank AS page_rank,p.at AS page_at,
        count(*) OVER (PARTITION BY r.kind,r.id,r.code,r.service,r.image) AS occurrences
    FROM page p JOIN reasons r USING(kind,id)
    ORDER BY r.kind,r.id,r.code,r.service,r.image,r.at NULLS LAST,r.target,r.evidence
), update_targets AS (
    -- Resolve one alert per update type, even if a Stack has many images.
    SELECT DISTINCT ON (e.kind,e.id,e.type) e.kind,e.id,e.type,e.target
    FROM events e JOIN page USING(kind,id)
    WHERE e.type IN ('DeploymentImageUpdateAvailable','StackImageUpdateAvailable','StackGitUpdateAvailable')
    ORDER BY e.kind,e.id,e.type,e.createdat,e.target
), detail AS (
    -- Group the page in one pass so each resource does not rescan all fleet reasons.
    SELECT r.kind,r.id,o.platform_id AS "platformId",pl.name AS "platformName",o.name,o.state,
        r.page_priority AS priority,r.page_rank AS rank,r.page_at AS at,
        jsonb_agg(jsonb_build_object('code',r.code,'target',coalesce(r.target,u.target),'occurrences',r.occurrences,
              'observedAt',coalesce(r.at,problem.at),
              'evidence',coalesce(r.evidence, CASE WHEN length(problem.message)>2048 THEN left(problem.message,2047)||'…' ELSE problem.message END),
              'currentEvidence',r.current,'image',r.image,'service',r.service,
              'imageDetails',coalesce(r.image_details,'[]'::jsonb),
              'findings',CASE WHEN r.code='Policy findings' THEN sc.findings WHEN r.code='Security check unverified' THEN array_remove(ARRAY[sc.attemptissue],NULL) END,
              'truncated',CASE WHEN r.code='Policy findings' THEN sc.truncated END) ORDER BY r.priority,r.rank,r.at NULLS LAST,r.code,r.service,r.image,r.target,r.evidence) AS reasons
    FROM preview_reasons r JOIN owners o USING(kind,id)
    LEFT JOIN platforms pl ON pl.id=o.platform_id AND o.kind<>'Platform'
        AND ($2 OR $7::integer IN (SELECT permission FROM global_grants) OR ($7,pl.id) IN (SELECT permission,id FROM grants))
    LEFT JOIN update_targets u ON u.kind=r.kind AND u.id=r.id AND u.type=CASE
        WHEN r.code='New Git commit' THEN 'StackGitUpdateAvailable'
        WHEN r.code='Image update' AND r.kind='Deployment' THEN 'DeploymentImageUpdateAvailable'
        WHEN r.code='Image update' AND r.kind='Stack' THEN 'StackImageUpdateAvailable'
    END
    LEFT JOIN LATERAL (
        SELECT findings,truncated,attemptissue FROM workloadsecuritychecks
        WHERE r.code IN ('Policy findings','Security check unverified') AND id=r.id LIMIT 1
    ) sc ON true
    -- Enrich only the authorized page. Do not rank by diagnostic time or
    -- include configuration snapshots in the dashboard response.
    LEFT JOIN LATERAL (
        SELECT a.createdat AS at, a.message #>> '{}' AS message
        FROM (
            -- Select the latest lifecycle event before testing its outcome.
            -- A successful retry supersedes an error, a rename or edit does not.
            SELECT createdat,CASE
                WHEN status NOT IN ('Failure','Warning') THEN NULL
                WHEN NOT pg_input_is_valid(info,'jsonb') THEN NULL
                WHEN eventtype IN ('DeploymentApplied','StackApplied','StackRollback')
                    THEN info::jsonb #> '{Result,Message}'
                WHEN eventtype IN ('DeploymentDegraded','StackDegraded','StackDriftDetected',
                                   'DeploymentOperationRejected','StackOperationRejected','StackOperationUnconfirmed')
                    THEN info::jsonb->'Reason'
            END AS message
            FROM activityevents
            WHERE r.code IN ('Failed','Degraded') AND r.kind IN ('Deployment','Stack')
              AND resourceid=r.id AND resourcetype=r.kind AND platformid=o.platform_id
              AND eventtype IN ('DeploymentApplied','DeploymentStarted','DeploymentStopped','DeploymentPaused',
                                'DeploymentDegraded','DeploymentOperationRejected',
                                'StackApplied','StackRollback','StackStarted','StackStopped','StackPaused',
                                'StackDegraded','StackDriftDetected','StackDriftResolved',
                                'StackOperationRejected','StackOperationUnconfirmed')
            ORDER BY createdat DESC,id DESC LIMIT 1
        ) a
        WHERE jsonb_typeof(a.message)='string'
        UNION ALL
        SELECT CASE WHEN s.dockerserviceid IS NULL THEN s.completedat ELSE live.observedat END,
            CASE WHEN s.dockerserviceid IS NULL THEN s.resultmessage
                 WHEN r.code='Degraded' THEN format('%s of %s tasks are running.',live.runningtaskcount,live.desiredtaskcount)
                 ELSE live.updatemessage END
        FROM swarmservices s
        LEFT JOIN swarmserviceprojections live ON live.platformid=s.platformid AND live.dockerserviceid=s.dockerserviceid
        WHERE r.kind='SwarmService' AND r.code IN ('Failed','Degraded') AND s.id=r.id
          AND ((s.dockerserviceid IS NULL AND s.operationstate IN ('Rejected','NotAccepted','Canceled','OwnershipConflict'))
               OR (live.swarmserviceid=s.id AND live.ownership<>'OwnershipConflict' AND NOT live.isstale))
        UNION ALL
        -- Keep the latest-run search index-only. Fetch text by run ID only for displayed policies.
        SELECT b.completedat,coalesce(nullif(btrim(b.errormessage),''),b.warnings->>0)
        FROM backupruns b
        WHERE r.kind='BackupPolicy' AND r.code LIKE 'Backup %' AND b.id=r.target AND b.backuppolicyid=r.id
    ) problem ON true
    GROUP BY r.kind,r.id,o.platform_id,pl.name,o.name,o.state,r.page_priority,r.page_rank,r.page_at
)
SELECT jsonb_build_object('states','[]'::jsonb,'alerts',0,
    'security',count(*) FILTER(WHERE security),'securityState',(SELECT state FROM coverage),
    'securityValidUntil',(SELECT valid_until FROM coverage),
    -- Classify at the transaction snapshot, but subtract time already spent
    -- reading it. An expiry during the read needs an immediate refresh.
    'securityValidForMs',(SELECT greatest(0,ceil(extract(epoch FROM valid_until-clock_timestamp())*1000)::bigint)
                          FROM attention_deadline WHERE valid_until IS NOT NULL),
    'canConfigureSecurity',EXISTS(SELECT FROM configurable),
    'securityPlatformId',(SELECT min(id::text) FROM configurable HAVING count(*)=1),
    'backups',count(*) FILTER(WHERE backup),'securityTotal',count(*) FILTER(WHERE security_member),
    'total',count(*),'problems',count(*) FILTER(WHERE problem),'updates',count(*) FILTER(WHERE update),
    'rows',coalesce((SELECT jsonb_agg(to_jsonb(d)-'priority'-'rank'-'at' ORDER BY priority,rank,at NULLS LAST,kind,id) FROM detail d),'[]'))
FROM classified
