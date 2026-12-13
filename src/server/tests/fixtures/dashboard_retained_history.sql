INSERT INTO backuppolicies(id,backuprepositoryid,createdbyactorid,name,normalizedname,runasactorid,source)
SELECT gen_random_uuid(),backuprepositoryid,createdbyactorid,'Archive','history-archive',runasactorid,source
FROM backuppolicies WHERE normalizedname='r4-payments-daily';

-- The newest queued failure completed before the success. A later cancellation is ignored.
INSERT INTO backupruns(id,backuppolicyid,backuprepositoryid,policynamesnapshot,repositorytypesnapshot,
    snapshotavailability,sourcesnapshot,status,trigger,triggeredbyactorid,queuedat,completedat)
SELECT gen_random_uuid(),p.id,p.backuprepositoryid,p.name,'Local','Unavailable','{}',
    CASE WHEN n=4001 THEN 'Cancelled' ELSE 'Failed' END,'Scheduled',p.runasactorid,
    now()-interval '3 days'+n*interval '1 second',
    CASE WHEN n=4001 THEN now()+interval '1 hour' ELSE now()-interval '3 days'+n*interval '2 seconds' END
FROM backuppolicies p CROSS JOIN generate_series(1,4001) n WHERE p.normalizedname IN ('r4-payments-daily','history-archive');
UPDATE backupruns SET queuedat=now()-interval '10 days' WHERE status='Succeeded' AND policynamesnapshot='payments-daily';

INSERT INTO alertevents(id,alertruleid,deduplicationkey,info,resourcetype,resourceid,resourcename,severity,type,resolvedat)
SELECT gen_random_uuid(),e.alertruleid,e.id::text||n,'{}',e.resourcetype,e.resourceid,e.resourcename,e.severity,e.type,now()
FROM alertevents e CROSS JOIN generate_series(1,5000) n WHERE e.deduplicationkey IN ('r4-host','r4-workload','r4-update');
ANALYZE backupruns;
ANALYZE backuppolicies;
ANALYZE alertevents;

-- Mix 300 Stacks with the existing 10,000 Deployments. Only two new Stacks
-- match each fixture tag, and the limited viewer only has a Deployment grant.
INSERT INTO stacks(id,name,createdbyactorid,driftpolicy,stacksource,stackupdatestate)
SELECT gen_random_uuid(),'plan-stack-'||i,createdbyactorid,'{}','Inline','{}'
FROM stacks CROSS JOIN generate_series(1,299) i WHERE name='web-stack';
INSERT INTO stackreleases(id,stackid,platformid,createdbyactorid,spec,status,version)
SELECT gen_random_uuid(),s.id,p.id,s.createdbyactorid,'{}','Running','1'
FROM stacks s CROSS JOIN platforms p WHERE s.name LIKE 'plan-stack-%' AND p.name='Scale fixture';
UPDATE stacks s SET currentstackreleaseid=r.id FROM stackreleases r
WHERE r.stackid=s.id AND s.name LIKE 'plan-stack-%';
INSERT INTO resourcetags(resourcetype,resourceid,tagid,createdbyactorid)
SELECT 'Stack',s.id,t.id,s.createdbyactorid FROM stacks s CROSS JOIN tags t
WHERE s.name IN ('plan-stack-1','plan-stack-2') AND t.name LIKE 'fixture-%';
ANALYZE stacks;
ANALYZE stackreleases;
ANALYZE deployments;
ANALYZE workloadsecuritychecks;
