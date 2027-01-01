-- Citadel Rust declarative schema authority.

-- Extensions

CREATE EXTENSION IF NOT EXISTS pg_trgm WITH SCHEMA public;

-- Functions

CREATE FUNCTION advance_image_registry_generation() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    UPDATE imageupdateregistrygeneration SET generation=generation+1;
    RETURN NULL;
END $$;

CREATE FUNCTION advance_stack_git_check_revision() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    NEW.gitcheckrevision := gen_random_uuid();
    RETURN NEW;
END $$;

CREATE FUNCTION build_spec_ids(document jsonb) RETURNS SETOF uuid
    LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE
    AS $_$
    SELECT DISTINCT (value #>> '{}')::uuid
    FROM jsonb_path_query(document, 'strict $.** ? (@.type() == "string")') value
    WHERE (value #>> '{}') COLLATE "C" ~ '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
$_$;

CREATE FUNCTION dirty_platform_security_checks() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    UPDATE workloadsecuritychecks SET generation=generation+1,attempt=NULL,continuation=NULL,outcome='Pending',dueat=least(dueat,now()+interval '3 seconds')
    WHERE platformid=CASE WHEN TG_TABLE_NAME='platforms' THEN NEW.id ELSE (to_jsonb(NEW)->>'platformid')::uuid END;
    PERFORM pg_notify('citadel_schedules','PlatformSecurity');
    PERFORM pg_notify('citadel_platform_findings',coalesce(to_jsonb(NEW)->>'platformid',NEW.id::text));
    RETURN NULL;
END $$;

CREATE FUNCTION dirty_swarm_member_security_check() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
DECLARE workload uuid;
BEGIN
    FOR workload IN
        SELECT DISTINCT id FROM unnest(ARRAY[OLD.stackid, OLD.swarmserviceid, NEW.stackid, NEW.swarmserviceid]) AS owners(id)
        WHERE id IS NOT NULL ORDER BY id
    LOOP
        PERFORM refresh_workload_security_check(workload);
    END LOOP;
    RETURN NULL;
END $$;

CREATE FUNCTION dirty_workload_security_check() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
DECLARE old_owner uuid; new_owner uuid;
BEGIN
    IF TG_TABLE_NAME='containers' THEN
        IF TG_OP<>'INSERT' THEN old_owner:=coalesce(OLD.deploymentid,OLD.stackid); END IF;
        IF TG_OP<>'DELETE' THEN new_owner:=coalesce(NEW.deploymentid,NEW.stackid); END IF;
    ELSIF TG_TABLE_NAME IN ('stackswarmnamespacereservations','swarmserviceprojections','stackreleases') THEN
        IF TG_OP<>'INSERT' THEN old_owner:=OLD.stackid; END IF;
        IF TG_OP<>'DELETE' THEN new_owner:=NEW.stackid; END IF;
    ELSE new_owner:=NEW.id;
    END IF;
    IF old_owner IS DISTINCT FROM new_owner THEN PERFORM refresh_workload_security_check(old_owner); END IF;
    PERFORM refresh_workload_security_check(new_owner);
    IF TG_TABLE_NAME='containers' AND new_owner IS NOT NULL THEN
        UPDATE workloadsecuritychecks SET previouslybound=true WHERE id=new_owner AND NOT previouslybound;
    END IF;
    RETURN NULL;
END $$;

CREATE FUNCTION invalidate_container_health_on_state_change() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    IF NEW.state IS DISTINCT FROM OLD.state AND NEW.health IS NOT DISTINCT FROM OLD.health THEN
        NEW.health = NULL;
    END IF;
    RETURN NEW;
END;
$$;

CREATE FUNCTION invalidate_image_update_schedule() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    NEW.nextupdatecheck := '-infinity';
    NEW.checkrevision := OLD.checkrevision+1;
    RETURN NEW;
END $$;

CREATE FUNCTION notify_dashboard_activity() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    PERFORM pg_notify('citadel_dashboard_changes', 'activity');
    RETURN NULL;
END;
$$;

CREATE FUNCTION notify_dashboard_definition() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    PERFORM pg_notify('citadel_dashboard_changes', COALESCE(NEW.id, OLD.id)::text);
    RETURN NULL;
END;
$$;

CREATE FUNCTION notify_resource_schedule() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    IF TG_ARGV[1]='key' THEN
        PERFORM pg_notify('citadel_schedules', TG_ARGV[0]||':'||COALESCE(NEW.id,OLD.id)::text);
    ELSE
        PERFORM pg_notify('citadel_schedules', TG_ARGV[0]);
    END IF;
    RETURN NULL;
END $$;

CREATE FUNCTION notify_stack_release_schedule() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
DECLARE
    source_type text;
BEGIN
    SELECT stacksource INTO source_type FROM stacks
    WHERE id=NEW.stackid AND currentstackreleaseid=NEW.id;
    IF NOT FOUND THEN RETURN NULL; END IF;

    IF source_type='Git' AND
       (CASE WHEN COALESCE(OLD.spec->>'CommitSha','')='' THEN
            ARRAY[OLD.spec->>'GitRepoId',NULLIF(OLD.spec->>'Branch','')] END)
       IS DISTINCT FROM
       (CASE WHEN COALESCE(NEW.spec->>'CommitSha','')='' THEN
            ARRAY[NEW.spec->>'GitRepoId',NULLIF(NEW.spec->>'Branch','')] END)
    THEN
        -- One family wake recomputes the minimum across former and new repositories.
        PERFORM pg_notify('citadel_schedules','Git');
    ELSE
        PERFORM pg_notify('citadel_schedules','Catalog');
    END IF;
    RETURN NULL;
END $$;

CREATE FUNCTION number_container_health_history() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    -- Keep the existing installation-wide admission ordering. The critical
    -- section now performs indexed tail deletion rather than a retained scan.
    PERFORM pg_advisory_xact_lock(680224102);
    INSERT INTO containerhealthhistorycounters(containerid,platformid,lastid,samples,changes)
    VALUES(NEW.containerid,NEW.platformid,NEW.id,(NEW.origin='Sample')::integer,(NEW.origin<>'Sample')::integer)
    ON CONFLICT(containerid) DO UPDATE SET
        lastid=EXCLUDED.lastid,
        samples=containerhealthhistorycounters.samples+EXCLUDED.samples,
        changes=containerhealthhistorycounters.changes+EXCLUDED.changes
    RETURNING CASE WHEN NEW.origin='Sample' THEN samples ELSE changes END INTO NEW.retentionordinal;
    RETURN NEW;
END;
$$;

CREATE FUNCTION record_build_spec_ids() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    IF TG_OP = 'UPDATE' AND NEW.id=OLD.id AND NEW.spec=OLD.spec THEN
        RETURN NULL;
    END IF;
    IF TG_OP <> 'INSERT' THEN
        DELETE FROM buildspecassignments WHERE ownertable=TG_RELID AND ownerid=OLD.id;
    END IF;
    IF TG_OP <> 'DELETE' THEN
        INSERT INTO buildspecassignments SELECT TG_RELID, NEW.id, build_spec_ids(NEW.spec);
    END IF;
    RETURN NULL;
END $$;

CREATE FUNCTION record_container_health_transition() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
DECLARE
    latest_id bigint;
    periodic boolean := false;
    ordinal bigint;
    inspection_ms bigint := (NEW.health->>'observedAt')::bigint;
BEGIN
    IF TG_OP = 'UPDATE' AND NEW.state IS NOT DISTINCT FROM OLD.state
        AND (NEW.health->'configuration', NEW.health->'result', NEW.health->'oomKilled', NEW.health->'exitCode')
            IS NOT DISTINCT FROM
            (OLD.health->'configuration', OLD.health->'result', OLD.health->'oomKilled', OLD.health->'exitCode') THEN
        -- Statistics, repeated delivery, stale evidence and heartbeats cannot create samples.
        -- Admit at most one unchanged inspection per UTC minute, without synthesizing missed minutes.
        IF NEW.health->>'configuration' IS DISTINCT FROM 'Enabled'
            OR inspection_ms IS NULL
            OR inspection_ms / 60000 <= COALESCE((OLD.health->>'observedAt')::bigint / 60000, inspection_ms / 60000)
            OR inspection_ms NOT BETWEEN floor(extract(epoch FROM clock_timestamp()) * 1000)::bigint - 180000
                AND floor(extract(epoch FROM clock_timestamp()) * 1000)::bigint THEN
            RETURN NEW;
        END IF;
        periodic := true;
    END IF;
    -- Acquire before identity allocation to preserve global sequence ordering.
    PERFORM pg_advisory_xact_lock(680224102);
    INSERT INTO containerhealthtransitions(containerid,platformid,dockernodeid,dockercontainerid,observedat,state,health,origin)
    VALUES(NEW.id,NEW.platformid,NEW.dockernodeid,NEW.dockercontainerid,
        CASE WHEN periodic THEN inspection_ms / 1000 ELSE COALESCE(NEW.projectionobservedat,NEW.updated) END,
        NEW.state,NEW.health,
        CASE WHEN periodic THEN 'Sample' WHEN NEW.health IS NULL THEN 'Lifecycle' ELSE 'Inspection' END)
    RETURNING id,retentionordinal INTO latest_id,ordinal;
    DELETE FROM containerhealthtransitions WHERE id <= latest_id - 100000;
    DELETE FROM containerhealthhistorycounters WHERE lastid <= latest_id - 100000;
    -- Age expiry belongs to the existing lease-owned maintenance sweep. Reads
    -- still enforce seven days, and the synchronous global/local caps remain.
    IF periodic THEN
        DELETE FROM containerhealthtransitions WHERE id IN (
            SELECT id FROM containerhealthtransitions WHERE containerid=NEW.id AND origin='Sample' AND retentionordinal<=ordinal-10080
        );
    ELSE
        DELETE FROM containerhealthtransitions WHERE id IN (
            SELECT id FROM containerhealthtransitions WHERE containerid=NEW.id AND origin<>'Sample' AND retentionordinal<=ordinal-200
        );
    END IF;
    RETURN NEW;
END;
$$;

CREATE FUNCTION refresh_workload_security_check(workload uuid) RETURNS void
    LANGUAGE plpgsql
    AS $$
DECLARE target uuid;
BEGIN
    IF workload IS NULL THEN RETURN; END IF;
    INSERT INTO workloadsecuritychecks(id,platformid,deploymentid,stackid,swarmserviceid,dueat)
    SELECT id,platformid,CASE WHEN kind=1 THEN id END,CASE WHEN kind=2 THEN id END,
        CASE WHEN kind=20 THEN id END,now()+interval '3 seconds' FROM security_workloads WHERE id=workload
    ON CONFLICT(id) DO UPDATE SET platformid=excluded.platformid,generation=workloadsecuritychecks.generation+1,
        dueat=least(workloadsecuritychecks.dueat,excluded.dueat),attempt=NULL,continuation=NULL,outcome='Pending',
        findings=CASE WHEN workloadsecuritychecks.platformid=excluded.platformid THEN workloadsecuritychecks.findings ELSE '{}' END,
        completedat=CASE WHEN workloadsecuritychecks.platformid=excluded.platformid THEN workloadsecuritychecks.completedat END,
        observedat=CASE WHEN workloadsecuritychecks.platformid=excluded.platformid THEN workloadsecuritychecks.observedat END,
        validuntil=NULL,
        revision=CASE WHEN workloadsecuritychecks.platformid=excluded.platformid THEN workloadsecuritychecks.revision END,
        previouslybound=workloadsecuritychecks.previouslybound AND workloadsecuritychecks.platformid=excluded.platformid
    RETURNING platformid INTO target;
    IF target IS NOT NULL THEN
        PERFORM pg_notify('citadel_schedules','PlatformSecurity');
        PERFORM pg_notify('citadel_platform_findings',target::text);
    END IF;
END $$;

CREATE FUNCTION retained_host_updates(previous jsonb, incoming jsonb) RETURNS jsonb
    LANGUAGE sql IMMUTABLE
    AS $$
    SELECT CASE
        WHEN previous->>'queriedAt' IS NULL THEN incoming
        WHEN (incoming->>'queriedAt')::timestamptz < (previous->>'queriedAt')::timestamptz THEN previous
        WHEN incoming->>'queriedAt' IS NULL OR (incoming->>'unavailable')::boolean THEN
            previous || jsonb_build_object('checking', COALESCE((incoming->>'checking')::boolean,false),
                'unavailable',COALESCE((incoming->>'unavailable')::boolean,true))
        ELSE incoming END
$$;

CREATE FUNCTION statistics_delta(current_value double precision, previous_value double precision) RETURNS double precision
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    AS $$
 SELECT CASE WHEN current_value IS NULL OR previous_value IS NULL THEN NULL
     WHEN current_value>=previous_value THEN current_value-previous_value ELSE current_value END
$$;

CREATE FUNCTION statistics_owner(s bigint, k text, d uuid, st uuid, sv uuid, ds text, n text, r text, task text DEFAULT NULL::text) RETURNS bigint
    LANGUAGE plpgsql
    AS $$
DECLARE result bigint; captured_task text;
BEGIN
    IF k='Service' THEN
        SELECT COALESCE(task,dockertaskid) INTO captured_task FROM statisticssources WHERE id=s;
    END IF;
    SELECT id INTO result FROM statisticsowners WHERE sourceid=s AND kind=k
        AND (deploymentid,stackid,servicestackid,swarmserviceid,dockerserviceid,dockertaskid,servicename,replicakey)
        IS NOT DISTINCT FROM (d,CASE WHEN k='Workload' THEN st END,CASE WHEN k='Service' THEN st END,sv,ds,captured_task,n,r);
    IF FOUND THEN RETURN result; END IF;
    INSERT INTO statisticsowners(sourceid,kind,deploymentid,stackid,servicestackid,swarmserviceid,dockerserviceid,dockertaskid,servicename,replicakey)
    VALUES(s,k,d,CASE WHEN k='Workload' THEN st END,CASE WHEN k='Service' THEN st END,sv,ds,captured_task,n,r) RETURNING id INTO result;
    RETURN result;
END;
$$;

CREATE FUNCTION statistics_partition(parent_name text, day_number bigint) RETURNS boolean
    LANGUAGE plpgsql
    AS $_$
DECLARE child_name text; occupied boolean;
BEGIN
    IF parent_name NOT IN ('statisticssamples','statisticsrollups','platformgaugerollups','platformiorollups','platformiocoarserollups') OR day_number<0 THEN
        RAISE EXCEPTION 'Invalid statistics partition';
    END IF;
    child_name := parent_name || '_d' || day_number;
    IF to_regclass('public.' || child_name) IS NOT NULL THEN
        IF NOT EXISTS(SELECT 1 FROM pg_inherits WHERE inhrelid=to_regclass('public.' || child_name)
            AND inhparent=to_regclass('public.' || parent_name)) THEN
            RAISE EXCEPTION 'Statistics partition name belongs to another relation';
        END IF;
        RETURN false;
    END IF;
    EXECUTE format('SELECT EXISTS(SELECT 1 FROM %I WHERE created >= $1 AND created < $2)',parent_name || '_default')
        INTO occupied USING day_number*86400,(day_number+1)*86400;
    -- Never detach a populated default partition or hide its observations.
    IF occupied THEN RETURN false; END IF;
    EXECUTE format('CREATE TABLE %I PARTITION OF %I FOR VALUES FROM (%s) TO (%s)',child_name,parent_name,day_number*86400,(day_number+1)*86400);
    EXECUTE format('ALTER TABLE %I SET (autovacuum_vacuum_scale_factor=0.05,autovacuum_vacuum_threshold=1000)',child_name);
    RETURN true;
END;
$_$;

CREATE FUNCTION statistics_sum(a double precision, b double precision) RETURNS double precision
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    AS $$
 SELECT CASE WHEN a IS NULL AND b IS NULL THEN NULL ELSE COALESCE(a,0)+COALESCE(b,0) END
$$;

-- Tables

CREATE TABLE activityevents (
    id uuid NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL,
    eventtype text NOT NULL,
    info text NOT NULL,
    platformid uuid,
    resourceid uuid,
    resourcename text NOT NULL,
    resourcetype text NOT NULL,
    status text NOT NULL
);

CREATE TABLE actorroles (
    actorid uuid NOT NULL,
    roleid uuid NOT NULL
);

CREATE TABLE actors (
    id uuid NOT NULL,
    isenabled boolean DEFAULT true NOT NULL,
    type text NOT NULL
);

CREATE TABLE actorteammemberships (
    teamid uuid NOT NULL,
    memberactorid uuid NOT NULL
);

CREATE TABLE agentupdateoperations (
    id uuid NOT NULL,
    requestid uuid NOT NULL,
    actorid uuid NOT NULL,
    revision bigint DEFAULT 0 NOT NULL,
    operation jsonb NOT NULL,
    finished boolean DEFAULT false NOT NULL,
    createdat timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT agentupdateoperations_revision_check CHECK ((revision >= 0))
);

CREATE TABLE agentupdatesettings (
    id integer NOT NULL,
    schedule jsonb DEFAULT '{"cron": "0 3 * * *", "enabled": false, "targets": [], "timeZone": "UTC", "includeCore": false}'::jsonb NOT NULL,
    release jsonb,
    checkerror text,
    observations jsonb DEFAULT '[]'::jsonb NOT NULL,
    lastscheduledminute timestamp with time zone,
    availability jsonb,
    CONSTRAINT agentupdatesettings_id_check CHECK ((id = 1))
);

CREATE TABLE alertchannels (
    id uuid NOT NULL,
    alertdestination text NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL,
    isactive boolean DEFAULT true NOT NULL,
    name text NOT NULL,
    url text NOT NULL
);

CREATE TABLE alertdeliveryoutbox (
    id uuid NOT NULL,
    alerteventid uuid NOT NULL,
    alertchannelid uuid NOT NULL,
    attemptcount integer DEFAULT 0 NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    claimedat timestamp with time zone,
    claimowner uuid,
    deliveredat timestamp with time zone,
    lasterror text,
    nextattemptat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    status text DEFAULT 'Pending'::text NOT NULL,
    updatedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    CONSTRAINT ck_alertdeliveryoutbox_attemptcount CHECK ((attemptcount >= 0)),
    CONSTRAINT ck_alertdeliveryoutbox_status CHECK ((status = ANY (ARRAY['Pending'::text, 'Delivering'::text, 'DeadLetter'::text])))
);

CREATE TABLE alertevents (
    id uuid NOT NULL,
    acknowledgedat timestamp with time zone,
    acknowledgedbyactorid uuid,
    alertruleid uuid NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    deduplicationkey text NOT NULL,
    info json NOT NULL,
    openincidentkey text,
    resolutionnote text,
    resolvedat timestamp with time zone,
    resolvedbyactorid uuid,
    resourceid uuid,
    resourcename text NOT NULL,
    resourcetype text NOT NULL,
    severity text NOT NULL,
    type text NOT NULL,
    unmanagedcontainerid text GENERATED ALWAYS AS (
CASE
    WHEN (type = 'UnmanagedContainerCreated'::text) THEN (info ->> 'ContainerId'::text)
    ELSE NULL::text
END) STORED,
    updatedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL
);

CREATE TABLE alertobservationreceipts (
    observationid uuid NOT NULL,
    ruleid uuid NOT NULL
);

CREATE TABLE alertobservations (
    id uuid NOT NULL,
    payload jsonb NOT NULL,
    availableat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    claimowner uuid,
    claimedat timestamp with time zone,
    attempts integer DEFAULT 0 NOT NULL
);

CREATE TABLE alertrulechannels (
    alertruleid uuid NOT NULL,
    alertchannelid uuid NOT NULL
);

CREATE TABLE alertrules (
    id uuid NOT NULL,
    cooldownseconds integer,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL,
    description text,
    limitedto json NOT NULL,
    name text NOT NULL,
    quiethours json NOT NULL,
    requiredmatches integer,
    severity text NOT NULL,
    status text DEFAULT 'Enabled'::text NOT NULL,
    threshold double precision,
    type text NOT NULL
);

CREATE TABLE alertrulestates (
    alertruleid uuid NOT NULL,
    resourceid uuid NOT NULL,
    consecutivematches integer DEFAULT 3 NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL,
    lasttriggeredat timestamp with time zone,
    lastobservedat timestamp with time zone
);

CREATE TABLE backupdatahelpers (
    operationid uuid NOT NULL,
    name text NOT NULL,
    containerid text,
    cleaned boolean DEFAULT false NOT NULL
);

CREATE TABLE backuppolicies (
    id uuid NOT NULL,
    alertonfailure boolean DEFAULT true NOT NULL,
    archivedat timestamp with time zone,
    backuprepositoryid uuid NOT NULL,
    controlstartedat bigint,
    controlstate text DEFAULT 'Idle'::text NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL,
    cron text,
    currentrunid uuid,
    description text,
    enabled boolean DEFAULT true NOT NULL,
    firstsuccessfulrunat timestamp with time zone,
    keeplastsuccessful integer DEFAULT 14 NOT NULL,
    lastscheduledrunat timestamp with time zone,
    name text NOT NULL,
    normalizedname text NOT NULL,
    rowversion bigint DEFAULT 0 NOT NULL,
    runasactorid uuid NOT NULL,
    source jsonb NOT NULL,
    timezone text,
    timeoutseconds integer DEFAULT 14400 NOT NULL,
    updatedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    webhook jsonb
);

CREATE TABLE backuprepositories (
    id uuid NOT NULL,
    archivedat timestamp with time zone,
    controlstartedat bigint,
    controlstate text DEFAULT 'Idle'::text NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL,
    currentrunid uuid,
    lastcheckedat timestamp with time zone,
    lastprunedat timestamp with time zone,
    name text NOT NULL,
    normalizedname text NOT NULL,
    passwordsecretid uuid NOT NULL,
    rowversion bigint DEFAULT 0 NOT NULL,
    spec jsonb NOT NULL,
    status text NOT NULL,
    type text NOT NULL,
    updatedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL
);

CREATE TABLE backuprepositoryleases (
    backuprepositoryid uuid NOT NULL,
    createdat timestamp with time zone NOT NULL,
    expiresat timestamp with time zone NOT NULL,
    operationtype text NOT NULL,
    ownerrunid uuid NOT NULL,
    attemptid uuid,
    cleanupconfirmed boolean DEFAULT true NOT NULL,
    recoveryfenced boolean DEFAULT false NOT NULL,
    recoverycheckedat timestamp with time zone,
    coreworkactive boolean DEFAULT false NOT NULL
);

CREATE TABLE backuprepositoryvalidations (
    id uuid NOT NULL,
    backuprepositoryid uuid NOT NULL,
    lasterrorcode text,
    lasterrormessage text,
    lastvalidatedat timestamp with time zone NOT NULL,
    location text NOT NULL,
    platformid uuid,
    status text NOT NULL
);

CREATE TABLE backuprestorerunlogs (
    id uuid NOT NULL,
    backuprestorerunid uuid NOT NULL,
    createdat timestamp with time zone NOT NULL,
    message text NOT NULL,
    stream text NOT NULL
);

CREATE TABLE backuprestoreruns (
    id uuid NOT NULL,
    affectedcontainers jsonb DEFAULT '[]'::jsonb NOT NULL,
    backuprepositoryid uuid NOT NULL,
    backuprunid uuid NOT NULL,
    completedat timestamp with time zone,
    errorcode text,
    errormessage text,
    exitcode integer,
    overwriteexisting boolean NOT NULL,
    queuedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    sourcebackuprunitemid uuid,
    startedat timestamp with time zone,
    status text NOT NULL,
    targetdockernodeid text,
    targetnodehostname text,
    targetplatformid uuid NOT NULL,
    targetvolumecreatedbycitadel boolean NOT NULL,
    targetvolumename text NOT NULL,
    triggeredbyactorid uuid NOT NULL,
    warnings jsonb DEFAULT '[]'::jsonb NOT NULL,
    targethostpath text,
    attemptid uuid,
    nextattemptat timestamp with time zone
);

CREATE TABLE backuprunitems (
    id uuid NOT NULL,
    backuprunid uuid NOT NULL,
    bytesadded bigint,
    bytesprocessed bigint,
    completedat timestamp with time zone,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    dockernodeid text,
    errorcode text,
    errormessage text,
    exitcode integer,
    filesprocessed bigint,
    nodehostname text,
    parentsnapshotid text,
    platformid uuid NOT NULL,
    resticsnapshotid text,
    startedat timestamp with time zone,
    status text NOT NULL,
    updatedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    volumename text NOT NULL,
    hostpath text
);

CREATE TABLE backuprunlogs (
    id uuid NOT NULL,
    backuprunid uuid NOT NULL,
    createdat timestamp with time zone NOT NULL,
    message text NOT NULL,
    stream text NOT NULL
);

CREATE TABLE backupruns (
    id uuid NOT NULL,
    backuppolicyid uuid NOT NULL,
    backuprepositoryid uuid NOT NULL,
    bytesadded bigint,
    bytesprocessed bigint,
    completedat timestamp with time zone,
    errorcode text,
    errormessage text,
    exitcode integer,
    filesprocessed bigint,
    parentsnapshotid text,
    policynamesnapshot text NOT NULL,
    queuedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    repositorytypesnapshot text NOT NULL,
    resticsnapshotid text,
    snapshotavailability text NOT NULL,
    sourcesnapshot jsonb NOT NULL,
    startedat timestamp with time zone,
    status text NOT NULL,
    trigger text NOT NULL,
    triggersourceid uuid,
    triggeredbyactorid uuid NOT NULL,
    warnings jsonb DEFAULT '[]'::jsonb NOT NULL,
    attemptid uuid,
    sourceplan jsonb,
    nextattemptat timestamp with time zone
);

CREATE TABLE backupsourceleases (
    sourcekey text NOT NULL,
    createdat timestamp with time zone NOT NULL,
    expiresat timestamp with time zone NOT NULL,
    operationtype text NOT NULL,
    ownerrunid uuid NOT NULL,
    attemptid uuid
);

CREATE TABLE buildagentpools (
    id uuid NOT NULL,
    archivedat timestamp with time zone,
    cleanuptimeoutseconds integer DEFAULT 600 NOT NULL,
    controlstartedat bigint,
    controlstate text DEFAULT 'Idle'::text NOT NULL,
    controltriggeredby uuid,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL,
    description text,
    enabled boolean DEFAULT true NOT NULL,
    failureretentionminutes integer DEFAULT 0 NOT NULL,
    heartbeattimeoutseconds integer DEFAULT 90 NOT NULL,
    lastvalidatedat timestamp with time zone,
    lastvalidationmessage text,
    lastvalidationstatus text DEFAULT 'NotTested'::text NOT NULL,
    unavailablesince timestamp with time zone,
    maxactivebuilders integer DEFAULT 1 NOT NULL,
    maximuminstancelifetimeseconds integer DEFAULT 7200 NOT NULL,
    name text NOT NULL,
    normalizedname text NOT NULL,
    provider text NOT NULL,
    providerspec jsonb NOT NULL,
    provisioningtimeoutseconds integer DEFAULT 600 NOT NULL,
    queuetimeoutseconds integer DEFAULT 3600 NOT NULL,
    registrationtimeoutseconds integer DEFAULT 300 NOT NULL,
    rowversion bigint DEFAULT 0 NOT NULL,
    updatedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    agentversion text
);

CREATE TABLE buildcompletionqueue (
    id uuid NOT NULL,
    buildrunid uuid NOT NULL,
    buildprojectid uuid NOT NULL,
    resourceid uuid NOT NULL,
    resourcetype text NOT NULL,
    status text DEFAULT 'Queued'::text NOT NULL,
    queuedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    startedat timestamp with time zone,
    CONSTRAINT buildcompletionqueue_resourcetype_check CHECK ((resourcetype = ANY (ARRAY['Deployment'::text, 'Stack'::text]))),
    CONSTRAINT buildcompletionqueue_status_check CHECK ((status = ANY (ARRAY['Queued'::text, 'Processing'::text])))
);

CREATE TABLE buildexecutorcleanupreceipts (
    attemptid uuid NOT NULL,
    runid uuid NOT NULL,
    daemonid text NOT NULL,
    authorityid uuid NOT NULL,
    admissiongeneration bigint NOT NULL,
    confirmedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    CONSTRAINT buildexecutorcleanupreceipts_admissiongeneration_check CHECK ((admissiongeneration > 0))
);

CREATE TABLE buildexecutorreservations (
    attemptid uuid NOT NULL,
    runid uuid NOT NULL,
    daemonid text NOT NULL,
    authorityid uuid NOT NULL,
    uncertain boolean DEFAULT false NOT NULL,
    reservedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    admissiongeneration bigint,
    dispatchstarted boolean DEFAULT true NOT NULL,
    CONSTRAINT buildexecutorreservations_admissiongeneration_check CHECK ((admissiongeneration > 0))
);

CREATE TABLE buildexecutors (
    daemonid text NOT NULL,
    authorityid uuid NOT NULL,
    buildcapacity integer NOT NULL,
    heavycapacity integer DEFAULT 2 NOT NULL,
    CONSTRAINT buildexecutors_buildcapacity_check CHECK (((buildcapacity >= 1) AND (buildcapacity <= 64))),
    CONSTRAINT buildexecutors_heavycapacity_check CHECK (((heavycapacity >= 1) AND (heavycapacity <= 64)))
);

CREATE TABLE buildprojects (
    id uuid NOT NULL,
    archivedat timestamp with time zone,
    branch text NOT NULL,
    buildagentpoolid uuid,
    buildargs jsonb DEFAULT '[]'::jsonb NOT NULL,
    buildsecrets jsonb DEFAULT '[]'::jsonb NOT NULL,
    builderkind text DEFAULT 'Platform'::text NOT NULL,
    contextpath text DEFAULT '.'::text NOT NULL,
    controlstartedat bigint,
    controlstate text DEFAULT 'Idle'::text NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL,
    currentrunid uuid,
    description text,
    dockerfilepath text DEFAULT 'Dockerfile'::text NOT NULL,
    enabled boolean DEFAULT true NOT NULL,
    gitrepositoryid uuid NOT NULL,
    imagerepository text NOT NULL,
    name text NOT NULL,
    normalizedname text NOT NULL,
    platformid uuid,
    pushtoregistry boolean DEFAULT true NOT NULL,
    registryid uuid,
    retentionruncount integer DEFAULT 20 NOT NULL,
    rowversion bigint DEFAULT 0 NOT NULL,
    tagtemplates jsonb DEFAULT '["{branch}-{shortSha}"]'::jsonb NOT NULL,
    target text,
    timeoutseconds integer DEFAULT 1800 NOT NULL,
    updatedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    webhook jsonb,
    CONSTRAINT "CK_BuildProjects_Builder_Target" CHECK ((((builderkind = 'Platform'::text) AND (platformid IS NOT NULL) AND (buildagentpoolid IS NULL)) OR ((builderkind = 'BuildAgentPool'::text) AND (platformid IS NULL) AND (buildagentpoolid IS NOT NULL))))
);

CREATE TABLE buildrunlogs (
    id uuid NOT NULL,
    buildrunid uuid NOT NULL,
    createdat timestamp with time zone NOT NULL,
    message text NOT NULL,
    stream text NOT NULL
);

CREATE TABLE buildruns (
    id uuid NOT NULL,
    branch text NOT NULL,
    buildargssnapshot jsonb DEFAULT '[]'::jsonb NOT NULL,
    buildprojectid uuid NOT NULL,
    buildsecretidssnapshot jsonb DEFAULT '[]'::jsonb NOT NULL,
    buildsecretssnapshot jsonb DEFAULT '[]'::jsonb NOT NULL,
    completedat timestamp with time zone,
    contextpath text NOT NULL,
    dockerfilepath text NOT NULL,
    errorcode text,
    errormessage text,
    exitcode integer,
    gitrepositoryid uuid NOT NULL,
    gitrepositorynamesnapshot text NOT NULL,
    imagedigest text,
    imagereferences jsonb DEFAULT '[]'::jsonb NOT NULL,
    imagerepository text NOT NULL,
    platformsnapshot jsonb NOT NULL,
    projectnamesnapshot text NOT NULL,
    queuedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    registrysnapshot jsonb NOT NULL,
    resolvedcommitsha text,
    startedat timestamp with time zone,
    status text NOT NULL,
    tagtemplatessnapshot jsonb DEFAULT '[]'::jsonb NOT NULL,
    target text,
    timeoutseconds integer NOT NULL,
    trigger text NOT NULL,
    triggersourceid uuid,
    triggeredbyactorid uuid NOT NULL,
    attemptid uuid,
    nextattemptat timestamp with time zone,
    CONSTRAINT ck_buildruns_active_attempt CHECK (((status <> ALL (ARRAY['Preparing'::text, 'Running'::text])) OR (attemptid IS NOT NULL)))
);

CREATE TABLE buildspecassignments (
    ownertable regclass NOT NULL,
    ownerid uuid NOT NULL,
    referenceid uuid NOT NULL
);

CREATE TABLE citadelinstanceidentity (
    id integer NOT NULL,
    createdat timestamp with time zone NOT NULL,
    instanceid uuid NOT NULL,
    CONSTRAINT "CK_CitadelInstanceIdentity_Singleton" CHECK ((id = 1))
);

-- Sequences

ALTER TABLE citadelinstanceidentity ALTER COLUMN id ADD GENERATED BY DEFAULT AS IDENTITY (
    SEQUENCE NAME citadelinstanceidentity_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1
);

-- Tables

CREATE TABLE containerhealthhistorycounters (
    containerid uuid NOT NULL,
    platformid uuid NOT NULL,
    lastid bigint NOT NULL,
    samples bigint DEFAULT 0 NOT NULL,
    changes bigint DEFAULT 0 NOT NULL
);

CREATE TABLE containerhealthtransitions (
    id bigint NOT NULL,
    containerid uuid NOT NULL,
    platformid uuid NOT NULL,
    dockernodeid text,
    dockercontainerid text NOT NULL,
    observedat bigint NOT NULL,
    recordedat timestamp with time zone DEFAULT now() NOT NULL,
    state text NOT NULL,
    health jsonb,
    origin text NOT NULL,
    retentionordinal bigint NOT NULL
)
WITH (autovacuum_vacuum_scale_factor='0.05', autovacuum_vacuum_threshold='1000');

-- Sequences

ALTER TABLE containerhealthtransitions ALTER COLUMN id ADD GENERATED ALWAYS AS IDENTITY (
    SEQUENCE NAME containerhealthtransitions_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1
);

-- Tables

CREATE TABLE containerpolicyfindings (
    containerid uuid NOT NULL,
    dockercontainerid text NOT NULL,
    platformid uuid NOT NULL,
    deploymentid uuid,
    stackid uuid,
    operationid uuid NOT NULL,
    policyrevision bigint NOT NULL,
    evaluatedat timestamp with time zone NOT NULL,
    findings text[] NOT NULL,
    CONSTRAINT containerpolicyfindings_check CHECK ((num_nonnulls(deploymentid, stackid) = 1)),
    CONSTRAINT containerpolicyfindings_findings_check CHECK ((cardinality(findings) <= 64))
);

CREATE TABLE containers (
    id uuid NOT NULL,
    composereplicanumber text,
    mounts jsonb,
    containeroperationid uuid,
    controlstartedat bigint,
    controlstate text DEFAULT 'Idle'::text,
    controltriggeredby uuid,
    created bigint NOT NULL,
    deploymentid uuid,
    dockercontainerid text NOT NULL,
    dockerimageid text NOT NULL,
    dockernodeid text,
    hascitadelownershiplabels boolean DEFAULT false NOT NULL,
    imageid uuid,
    isswarmtask boolean DEFAULT false NOT NULL,
    issystem boolean DEFAULT false NOT NULL,
    name text NOT NULL,
    platformid uuid NOT NULL,
    ports json NOT NULL,
    projectionobservedat bigint,
    projectionstalereason text,
    projectionstalesince bigint,
    rowversion bigint DEFAULT 0 NOT NULL,
    stack text,
    stackid uuid,
    state text NOT NULL,
    systemrole text,
    updated bigint NOT NULL,
    health jsonb,
    composeservicename text,
    healthstoprequestedat bigint
);

CREATE TABLE statisticsrollups (
    sourceid bigint NOT NULL,
    ownerid bigint,
    created bigint NOT NULL,
    cpuusage double precision NOT NULL,
    memoryactive double precision NOT NULL,
    memorycache double precision NOT NULL,
    memorylimit double precision NOT NULL,
    rxbytes double precision NOT NULL,
    txbytes double precision NOT NULL,
    blockreadbytes double precision,
    blockwritebytes double precision,
    samplecount integer NOT NULL,
    readcount integer NOT NULL,
    writecount integer NOT NULL,
    lastcreated bigint NOT NULL,
    firstcounters double precision[] NOT NULL,
    lastcounters double precision[] NOT NULL,
    counterdeltas double precision[] NOT NULL,
    counterdurations bigint[] NOT NULL,
    peaks double precision[] NOT NULL,
    memoryactivecache double precision,
    CONSTRAINT statisticsrollups_samplecount_check CHECK ((samplecount > 0))
)
PARTITION BY RANGE (created);

CREATE TABLE statisticssamples (
    sourceid bigint NOT NULL,
    ownerid bigint,
    created bigint NOT NULL,
    cpuusage double precision NOT NULL,
    memoryactive double precision NOT NULL,
    memorycache double precision NOT NULL,
    memorylimit double precision NOT NULL,
    rxbytes double precision NOT NULL,
    txbytes double precision NOT NULL,
    blockreadbytes double precision,
    blockwritebytes double precision,
    memoryactivecache double precision
)
PARTITION BY RANGE (created);

-- Views

CREATE VIEW statisticsobservations AS
 SELECT s.sourceid,
    s.ownerid,
    s.created,
    s.cpuusage,
    s.memoryactive,
    s.memorycache,
    s.memorylimit,
    s.rxbytes,
    s.txbytes,
    s.blockreadbytes,
    s.blockwritebytes,
    1 AS samplecount,
    ((s.blockreadbytes IS NOT NULL))::integer AS readcount,
    ((s.blockwritebytes IS NOT NULL))::integer AS writecount,
    s.created AS lastcreated,
    ARRAY[s.rxbytes, s.txbytes, s.blockreadbytes, s.blockwritebytes] AS firstcounters,
    ARRAY[s.rxbytes, s.txbytes, s.blockreadbytes, s.blockwritebytes] AS lastcounters,
    ARRAY[NULL::double precision, NULL::double precision, NULL::double precision, NULL::double precision] AS counterdeltas,
    ARRAY[(0)::bigint, (0)::bigint, (0)::bigint, (0)::bigint] AS counterdurations,
    ARRAY[s.cpuusage, s.memoryactive, s.memorycache, s.memorylimit] AS peaks,
    s.memoryactivecache
   FROM statisticssamples s
UNION ALL
 SELECT statisticsrollups.sourceid,
    statisticsrollups.ownerid,
    statisticsrollups.created,
    statisticsrollups.cpuusage,
    statisticsrollups.memoryactive,
    statisticsrollups.memorycache,
    statisticsrollups.memorylimit,
    statisticsrollups.rxbytes,
    statisticsrollups.txbytes,
    statisticsrollups.blockreadbytes,
    statisticsrollups.blockwritebytes,
    statisticsrollups.samplecount,
    statisticsrollups.readcount,
    statisticsrollups.writecount,
    statisticsrollups.lastcreated,
    statisticsrollups.firstcounters,
    statisticsrollups.lastcounters,
    statisticsrollups.counterdeltas,
    statisticsrollups.counterdurations,
    statisticsrollups.peaks,
    statisticsrollups.memoryactivecache
   FROM statisticsrollups;

-- Tables

CREATE TABLE statisticssources (
    id bigint NOT NULL,
    platformid uuid NOT NULL,
    containerid uuid,
    dockertaskid text,
    compacteduntil bigint DEFAULT 0 NOT NULL,
    CONSTRAINT statisticssources_check CHECK (((containerid IS NOT NULL) OR (dockertaskid IS NOT NULL)))
);

-- Views

CREATE VIEW containerstats AS
 SELECT src.containerid,
    s.created,
    s.cpuusage,
    s.memoryactive,
    s.memorycache,
    s.memorylimit,
    s.rxbytes,
    s.txbytes,
    s.blockreadbytes,
    s.blockwritebytes,
    s.samplecount,
    s.readcount,
    s.writecount,
    s.lastcreated,
    s.firstcounters,
    s.lastcounters,
    s.counterdeltas,
    s.counterdurations,
    s.peaks,
    s.memoryactivecache
   FROM ((statisticsobservations s
     JOIN statisticssources src ON ((src.id = s.sourceid)))
     JOIN containers c ON ((c.id = src.containerid)));

-- Tables

CREATE TABLE dashboards (
    id uuid NOT NULL,
    owneractorid uuid,
    name text NOT NULL,
    visibility text NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    configuration jsonb NOT NULL,
    createdat timestamp with time zone DEFAULT now() NOT NULL,
    updatedat timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT dashboards_configuration_check CHECK ((jsonb_typeof(configuration) = 'object'::text)),
    CONSTRAINT dashboards_name_check CHECK (((char_length(name) >= 1) AND (char_length(name) <= 128))),
    CONSTRAINT dashboards_revision_check CHECK ((revision > 0)),
    CONSTRAINT dashboards_visibility_check CHECK ((visibility = ANY (ARRAY['Private'::text, 'InstanceShared'::text, 'Restricted'::text])))
);

CREATE TABLE dataexecutorreservations (
    operationid uuid NOT NULL,
    platformid uuid NOT NULL,
    nodeid text,
    repositoryid uuid NOT NULL,
    ownerid uuid NOT NULL,
    attemptid uuid NOT NULL,
    daemonid text NOT NULL,
    authorityid uuid NOT NULL,
    admissiongeneration bigint NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    CONSTRAINT dataexecutorreservations_admissiongeneration_check CHECK ((admissiongeneration > 0))
);

CREATE TABLE deployments (
    id uuid NOT NULL,
    containeroperationid uuid,
    updatecheckid uuid,
    autoupdatestate_currentdigest text,
    autoupdatestate_lastcheckedat timestamp with time zone,
    autoupdatestate_lasterror text,
    autoupdatestate_remotedigest text,
    autoupdatestate_status text,
    controlstartedat bigint,
    controlstate text DEFAULT 'Idle'::text,
    controltriggeredby uuid,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL,
    description text,
    name text NOT NULL,
    platformid uuid NOT NULL,
    rowversion bigint DEFAULT 0 NOT NULL,
    spec jsonb NOT NULL,
    status text NOT NULL,
    applyfindings jsonb DEFAULT '[]'::jsonb NOT NULL,
    lastappliedconfigfiles jsonb DEFAULT '[]'::jsonb NOT NULL,
    lastappliedspec jsonb,
    applyingbindings jsonb,
    lastappliedbindings jsonb,
    applystoprequestedat bigint
);

CREATE TABLE edgeagentbindings (
    id uuid NOT NULL,
    agentfingerprint text NOT NULL,
    agentid uuid NOT NULL,
    agentpublickey text NOT NULL,
    capabilitiesjson json,
    clusterid text,
    connectionstatus text NOT NULL,
    createdatutc timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    dockerdaemonid text,
    dockerhostname text,
    dockernodeid text,
    firstenrolledatutc timestamp with time zone,
    lastauthenticatedatutc timestamp with time zone,
    lastconnectedatutc timestamp with time zone,
    lastdisconnectedatutc timestamp with time zone,
    lastheartbeatatutc timestamp with time zone,
    lastobservedserviceid text,
    lastobservedtaskid text,
    lastseenhostname text,
    lastseenversion text,
    platformid uuid NOT NULL,
    profile text DEFAULT 'Ordinary'::text NOT NULL,
    protocolversion integer DEFAULT 1 NOT NULL,
    resourceid uuid NOT NULL,
    resourcetype text DEFAULT 'Platform'::text NOT NULL,
    revocationreason text,
    revokedatutc timestamp with time zone,
    swarmrole text,
    updatedatutc timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL
);

CREATE TABLE edgeagentenrollments (
    id uuid NOT NULL,
    createdatutc timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL,
    expiresatutc timestamp with time zone NOT NULL,
    platformid uuid NOT NULL,
    resourceid uuid NOT NULL,
    resourcetype text DEFAULT 'Platform'::text NOT NULL,
    revokedatutc timestamp with time zone,
    tokenhash text NOT NULL,
    usedatutc timestamp with time zone
);

CREATE TABLE gitrepositories (
    id uuid NOT NULL,
    controlstartedat bigint,
    controlstate text DEFAULT 'Idle'::text,
    controltriggeredby uuid,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL,
    defaultbranch text NOT NULL,
    description text,
    credentialid uuid,
    associationversion bigint DEFAULT 1 NOT NULL,
    name text NOT NULL,
    onclone text,
    onpull text,
    rowversion bigint DEFAULT 0 NOT NULL,
    status text NOT NULL,
    syncintervalminutes integer DEFAULT 5,
    syncmode text DEFAULT 'PullInterval'::text NOT NULL,
    url text NOT NULL,
    webhook jsonb
);

CREATE TABLE gitrepositoryrefs (
    buildassociationversion bigint,
    synctrigger text DEFAULT 'Manual'::text NOT NULL,
    id uuid NOT NULL,
    branch text NOT NULL,
    gitrepositoryid uuid NOT NULL,
    lasterror text,
    lastsyncedat timestamp with time zone NOT NULL,
    resolvedcommitsha text,
    status text NOT NULL,
    gitcheckrevision uuid,
    CONSTRAINT gitrepositoryrefs_synctrigger_check CHECK ((synctrigger = ANY (ARRAY['Manual'::text, 'Poll'::text, 'Apply'::text, 'Webhook'::text])))
);

CREATE TABLE stackreleases (
    id uuid NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL,
    platformid uuid NOT NULL,
    resourcebindings json,
    source json,
    spec jsonb NOT NULL,
    stackid uuid NOT NULL,
    status text NOT NULL,
    version text NOT NULL,
    gitcheckrevision uuid,
    lastgitapplysyncat timestamp with time zone
);

CREATE TABLE stacks (
    id uuid NOT NULL,
    applyservices text[] DEFAULT '{}'::text[] NOT NULL,
    containeroperationid uuid,
    controlstartedat bigint,
    controlstate text DEFAULT 'Idle'::text,
    controltriggeredby uuid,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL,
    currentstackreleaseid uuid,
    description text,
    driftpolicy json NOT NULL,
    name text NOT NULL,
    rowversion bigint DEFAULT 0 NOT NULL,
    stacksource text NOT NULL,
    stackupdatestate json NOT NULL,
    healthappliedspec jsonb,
    healthappliedplatformid uuid,
    checkedgitinputs uuid[],
    lastappliedcontainers text[] DEFAULT '{}'::text[] NOT NULL,
    applyfindings text[] DEFAULT '{}'::text[] NOT NULL,
    stateoperationid uuid,
    appliedservicemounts jsonb DEFAULT '[]'::jsonb NOT NULL,
    lastappliedgitcommitsha text,
    stateaction text,
    lastappliedfilesetid uuid,
    mixedfiles boolean DEFAULT false NOT NULL,
    lastappliedspec jsonb,
    applyingbindings jsonb,
    lastappliedbindings jsonb,
    CONSTRAINT stacks_applyfindings_check CHECK ((cardinality(applyfindings) <= 64)),
    CONSTRAINT stacks_stateaction_check CHECK ((stateaction = ANY (ARRAY['Start'::text, 'Stop'::text, 'Pause'::text, 'Resume'::text, 'Restart'::text])))
);

-- Views

CREATE VIEW git_schedule_branches AS
 SELECT repository.id,
    branches.branch,
    COALESCE(reference.lastsyncedat, repository.createdat) AS priority,
    COALESCE((reference.lastsyncedat + make_interval(mins => COALESCE(repository.syncintervalminutes, 5))), '-infinity'::timestamp with time zone) AS due,
    repository.xmin AS repository_version
   FROM ((gitrepositories repository
     CROSS JOIN LATERAL ( SELECT repository.defaultbranch AS branch
        UNION
         SELECT COALESCE(NULLIF((release.spec ->> 'Branch'::text), ''::text), repository.defaultbranch) AS "coalesce"
           FROM (stacks stack
             JOIN stackreleases release ON ((release.id = stack.currentstackreleaseid)))
          WHERE ((stack.stacksource = 'Git'::text) AND ((release.spec ->> 'GitRepoId'::text) = (repository.id)::text) AND (COALESCE((release.spec ->> 'CommitSha'::text), ''::text) = ''::text))) branches)
     LEFT JOIN gitrepositoryrefs reference ON (((reference.gitrepositoryid = repository.id) AND (reference.branch = branches.branch))))
  WHERE ((branches.branch <> ''::text) AND (repository.syncmode = 'PullInterval'::text) AND (repository.controlstate = 'Idle'::text) AND (NOT (COALESCE((reference.status = 'Degraded'::text), false) AND ((COALESCE(jsonb_array_length(((repository.onclone)::jsonb -> 'commands'::text)), 0) > 0) OR (COALESCE(jsonb_array_length(((repository.onpull)::jsonb -> 'commands'::text)), 0) > 0)))));

-- Tables

CREATE TABLE credentials (
    id uuid NOT NULL,
    name text NOT NULL,
    description text,
    usage text NOT NULL,
    method text NOT NULL,
    destination text NOT NULL,
    protectedconfiguration text NOT NULL CHECK (protectedconfiguration <> ''),
    rowversion bigint NOT NULL DEFAULT 1 CHECK (rowversion > 0),
    materialrevision bigint NOT NULL DEFAULT 1 CHECK (materialrevision > 0),
    createdbyactorid uuid NOT NULL,
    createdat timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updatedat timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT credential_method CHECK (
        (usage = 'Git' AND method IN ('Basic','Token','SshKey')) OR
        (usage = 'Registry' AND method IN ('DockerHub','GitHub','Custom')))
);

CREATE TABLE hostupdatealertstates (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    platformid uuid NOT NULL,
    nodeid text NOT NULL,
    queriedat timestamp with time zone NOT NULL,
    refreshedat timestamp with time zone NOT NULL,
    securitycount bigint,
    dueat timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT hostupdatealertstates_securitycount_check CHECK ((securitycount >= 0))
);

CREATE TABLE images (
    id uuid NOT NULL,
    containers integer DEFAULT 0 NOT NULL,
    controlstartedat bigint,
    controlstate text DEFAULT 'Idle'::text,
    controltriggeredby uuid,
    createdat timestamp with time zone NOT NULL,
    dockerimageid text NOT NULL,
    name text NOT NULL,
    platformid uuid NOT NULL,
    registryid uuid,
    rowversion bigint DEFAULT 0 NOT NULL,
    size double precision DEFAULT 0.0 NOT NULL,
    tags json NOT NULL,
    updatedat timestamp with time zone,
    checkregistrygeneration bigint DEFAULT 0 NOT NULL,
    nextupdatecheck timestamp with time zone DEFAULT '-infinity'::timestamp with time zone NOT NULL,
    checkrevision bigint DEFAULT 0 NOT NULL
);

CREATE TABLE imageupdateobservations (
    imageid uuid NOT NULL,
    reference text NOT NULL,
    registrykey uuid NOT NULL,
    registryrevision text NOT NULL,
    attemptedat timestamp with time zone NOT NULL,
    result jsonb NOT NULL
);

CREATE TABLE imageupdateregistrygeneration (
    singleton boolean DEFAULT true NOT NULL,
    generation bigint DEFAULT 0 NOT NULL,
    CONSTRAINT imageupdateregistrygeneration_singleton_check CHECK (singleton)
);

CREATE TABLE installedlicenses (
    id integer NOT NULL,
    fingerprint text NOT NULL,
    installedat timestamp with time zone NOT NULL,
    installedbyactorid uuid,
    lastvalidatedat timestamp with time zone,
    lastvalidationerrorcode text,
    lastvalidationstatus text,
    rawlicense text NOT NULL,
    CONSTRAINT "CK_InstalledLicenses_Singleton" CHECK ((id = 1))
);

-- Sequences

ALTER TABLE installedlicenses ALTER COLUMN id ADD GENERATED BY DEFAULT AS IDENTITY (
    SEQUENCE NAME installedlicenses_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1
);

-- Tables

CREATE TABLE instancedashboarddefault (
    singleton boolean DEFAULT true NOT NULL,
    dashboardid uuid NOT NULL,
    CONSTRAINT instancedashboarddefault_singleton_check CHECK (singleton)
);

CREATE TABLE instancerestarts (
    id integer NOT NULL,
    bootid uuid NOT NULL,
    activityid uuid NOT NULL,
    CONSTRAINT instancerestarts_id_check CHECK ((id = 1))
);

CREATE TABLE instancesetupstates (
    id smallint NOT NULL,
    updatechecksenabled boolean DEFAULT true NOT NULL,
    mfapolicy text DEFAULT 'Optional'::text NOT NULL,
    createdat timestamp with time zone NOT NULL,
    initialadministratoractorid uuid,
    initializedat timestamp with time zone,
    updatedat timestamp with time zone NOT NULL,
    updatecheckintervalhours integer DEFAULT 6 NOT NULL,
    instanceconfiguration jsonb DEFAULT '{}'::jsonb NOT NULL,
    updateregistrationdeferred boolean DEFAULT false NOT NULL,
    CONSTRAINT "CK_InstanceSetupStates_Singleton" CHECK ((id = 1)),
    CONSTRAINT "CK_InstanceSetupStates_State" CHECK ((((initializedat IS NULL) AND (initialadministratoractorid IS NULL)) OR ((initializedat IS NOT NULL) AND (initialadministratoractorid IS NOT NULL)))),
    CONSTRAINT ck_instancesetupstates_mfapolicy CHECK ((mfapolicy = ANY (ARRAY['Optional'::text, 'RequiredForAdministrators'::text, 'RequiredForAllUsers'::text]))),
    CONSTRAINT ck_instancesetupstates_updatecheckintervalhours CHECK ((updatecheckintervalhours = ANY (ARRAY[6, 12, 24]))),
    CONSTRAINT instancesetupstates_instanceconfiguration_check CHECK ((jsonb_typeof(instanceconfiguration) = 'object'::text))
);

-- Sequences

ALTER TABLE instancesetupstates ALTER COLUMN id ADD GENERATED BY DEFAULT AS IDENTITY (
    SEQUENCE NAME instancesetupstates_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1
);

-- Tables

CREATE TABLE instanceupdatechecks (
    id integer NOT NULL,
    lastattempt timestamp with time zone,
    lastsuccess timestamp with time zone,
    error text,
    available jsonb,
    availability jsonb,
    CONSTRAINT instanceupdatechecks_id_check CHECK ((id = 1))
);

CREATE TABLE instanceupdatediscoveries (
    instanceid uuid NOT NULL,
    version text NOT NULL,
    discoveredat timestamp with time zone NOT NULL
);

CREATE TABLE instanceupdateeventreceipts (
    operationid uuid NOT NULL,
    eventkey text NOT NULL
);

CREATE TABLE instanceupdateplans (
    id uuid NOT NULL,
    actorid uuid NOT NULL,
    expiresat timestamp with time zone NOT NULL,
    plan jsonb NOT NULL
);

CREATE TABLE instanceupdates (
    id uuid NOT NULL,
    instanceid uuid NOT NULL,
    actorid uuid NOT NULL,
    idempotencykey uuid NOT NULL,
    ownsinstallation boolean DEFAULT true NOT NULL,
    revision bigint NOT NULL,
    operation jsonb NOT NULL,
    completion jsonb,
    CONSTRAINT instanceupdates_revision_check CHECK ((revision >= 0))
);

CREATE TABLE internalsecretvalues (
    secretid uuid NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    encryptedvalue text NOT NULL,
    updatedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL
);

CREATE TABLE platforms (
    id uuid NOT NULL,
    address text NOT NULL,
    agentversion text,
    clusterid text,
    connectortype text NOT NULL,
    cpucount integer NOT NULL,
    description text,
    imagecount integer NOT NULL,
    memtotal bigint NOT NULL,
    name text NOT NULL,
    networkcount integer NOT NULL,
    platformdescriptor json NOT NULL,
    prunehistoricalswarmtaskcontainers boolean DEFAULT true NOT NULL,
    serverversion text,
    status text NOT NULL,
    volumecount integer NOT NULL,
    workloadpolicy jsonb DEFAULT '{"mode": "Enforced", "protections": ["Privileged", "EngineControlMount", "HostNamespaces", "HostDevices", "HostStorage", "AdditionalCapabilities", "ConfinementOverride", "NoNewPrivileges", "UnsafeSysctls"], "restrictLimits": false}'::jsonb NOT NULL,
    policyrevision bigint DEFAULT 0 NOT NULL,
    policychangedat timestamp with time zone,
    policychangedby uuid
);

-- Views

CREATE VIEW inventory_image_deadlines AS
 SELECT i.id,
        CASE
            WHEN (i.checkregistrygeneration < g.generation) THEN '-infinity'::timestamp with time zone
            ELSE i.nextupdatecheck
        END AS due
   FROM ((images i
     JOIN platforms p ON ((p.id = i.platformid)))
     CROSS JOIN imageupdateregistrygeneration g)
  WHERE ((i.controlstate = 'Idle'::text) AND (json_array_length(i.tags) > 0) AND (p.status = 'Online'::text) AND ((p.platformdescriptor ->> '$type'::text) = ANY (ARRAY['Docker'::text, 'DockerStandalone'::text])));

-- Tables

CREATE TABLE jobdiagnosticbuckets (
    bootid uuid NOT NULL,
    jobid text NOT NULL,
    bucket bigint NOT NULL,
    data jsonb NOT NULL,
    resolutionms bigint DEFAULT 300000 NOT NULL,
    CONSTRAINT jobdiagnosticbuckets_alignment CHECK (((bucket % resolutionms) = 0)),
    CONSTRAINT jobdiagnosticbuckets_resolutionms_check CHECK ((resolutionms = ANY (ARRAY[(300000)::bigint, (3600000)::bigint])))
);

CREATE TABLE jobdiagnosticevents (
    bootid uuid NOT NULL,
    sequence bigint NOT NULL,
    jobid text NOT NULL,
    observed bigint NOT NULL,
    kind text NOT NULL,
    problem jsonb
);

CREATE TABLE jobdiagnosticsessions (
    bootid uuid NOT NULL,
    flushsequence bigint NOT NULL,
    coreid uuid NOT NULL,
    version text NOT NULL,
    heartbeat bigint NOT NULL,
    stopped bigint,
    lostevents bigint DEFAULT 0 NOT NULL,
    snapshot jsonb NOT NULL
);

CREATE TABLE mfachallenges (
    id uuid NOT NULL,
    consumedat timestamp with time zone,
    createdat timestamp with time zone NOT NULL,
    expiresat timestamp with time zone NOT NULL,
    failedattempts integer DEFAULT 0 NOT NULL,
    userid uuid NOT NULL
);

CREATE TABLE mfasetupsessions (
    id uuid NOT NULL,
    consumedat timestamp with time zone,
    createdat timestamp with time zone NOT NULL,
    expiresat timestamp with time zone NOT NULL,
    protectedtotpsecret text NOT NULL,
    userid uuid NOT NULL
);

CREATE TABLE oidcexternallogins (
    id uuid NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    email text,
    providerid uuid NOT NULL,
    subject text NOT NULL,
    updatedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    userid uuid NOT NULL
);

CREATE TABLE oidcloginstates (
    id uuid NOT NULL,
    codeverifier text NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    expiresat timestamp with time zone NOT NULL,
    nonce text NOT NULL,
    providerid uuid NOT NULL,
    returnurl text NOT NULL,
    statehash text NOT NULL
);

CREATE TABLE oidcproviders (
    id uuid NOT NULL,
    allowemailautolink boolean DEFAULT false NOT NULL,
    allowedemaildomains text,
    autoprovisionusers boolean DEFAULT false NOT NULL,
    clientid text NOT NULL,
    clientsecretciphertext text,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL,
    defaultroleid uuid,
    description text,
    displayname text NOT NULL,
    enabled boolean DEFAULT true NOT NULL,
    issuer text NOT NULL,
    name text NOT NULL,
    requireemailverified boolean DEFAULT true NOT NULL,
    requiredclaimname text,
    requiredclaimvalues text,
    scopes text NOT NULL,
    updatedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL
);

CREATE TABLE permissions (
    id uuid NOT NULL,
    permissionlevel integer NOT NULL,
    resourcetype integer NOT NULL,
    roleid uuid NOT NULL,
    specificpermissions integer NOT NULL
);

CREATE TABLE personaldashboarddefaults (
    actorid uuid NOT NULL,
    dashboardid uuid NOT NULL
);

CREATE TABLE platformgaugerollups (
    sourceid bigint NOT NULL,
    created bigint NOT NULL,
    lastcreated bigint NOT NULL,
    samplecount integer NOT NULL,
    cpuusage double precision NOT NULL,
    memoryusage double precision NOT NULL,
    rxbytes double precision NOT NULL,
    txbytes double precision NOT NULL,
    diskusedbytes numeric,
    disktotalbytes numeric,
    diskusage double precision,
    diskcounts integer[] NOT NULL
)
PARTITION BY RANGE (created);

CREATE TABLE platformgaugerollups_default (
    sourceid bigint CONSTRAINT platformgaugerollups_sourceid_not_null NOT NULL,
    created bigint CONSTRAINT platformgaugerollups_created_not_null NOT NULL,
    lastcreated bigint CONSTRAINT platformgaugerollups_lastcreated_not_null NOT NULL,
    samplecount integer CONSTRAINT platformgaugerollups_samplecount_not_null NOT NULL,
    cpuusage double precision CONSTRAINT platformgaugerollups_cpuusage_not_null NOT NULL,
    memoryusage double precision CONSTRAINT platformgaugerollups_memoryusage_not_null NOT NULL,
    rxbytes double precision CONSTRAINT platformgaugerollups_rxbytes_not_null NOT NULL,
    txbytes double precision CONSTRAINT platformgaugerollups_txbytes_not_null NOT NULL,
    diskusedbytes numeric,
    disktotalbytes numeric,
    diskusage double precision,
    diskcounts integer[] CONSTRAINT platformgaugerollups_diskcounts_not_null NOT NULL
)
WITH (autovacuum_vacuum_scale_factor='0.05', autovacuum_vacuum_threshold='1000');

CREATE TABLE platformhistorysources (
    id bigint NOT NULL,
    platformid uuid NOT NULL,
    nodeid text NOT NULL,
    compacteduntil bigint DEFAULT 0 NOT NULL,
    coarseneduntil bigint DEFAULT 0 NOT NULL
);

-- Sequences

ALTER TABLE platformhistorysources ALTER COLUMN id ADD GENERATED ALWAYS AS IDENTITY (
    SEQUENCE NAME platformhistorysources_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1
);

-- Tables

CREATE TABLE platformiocoarserollups (
    sourceid bigint NOT NULL,
    containerid text NOT NULL COLLATE pg_catalog."C",
    created bigint NOT NULL,
    lastcreated bigint NOT NULL,
    firstcounters double precision[] NOT NULL,
    lastcounters double precision[] NOT NULL,
    counterdeltas double precision[] NOT NULL,
    counterdurations bigint[] NOT NULL,
    blockreadbytes double precision,
    blockwritebytes double precision,
    readcount integer NOT NULL,
    writecount integer NOT NULL
)
PARTITION BY RANGE (created);

CREATE TABLE platformiocoarserollups_default (
    sourceid bigint CONSTRAINT platformiocoarserollups_sourceid_not_null NOT NULL,
    containerid text CONSTRAINT platformiocoarserollups_containerid_not_null NOT NULL COLLATE pg_catalog."C",
    created bigint CONSTRAINT platformiocoarserollups_created_not_null NOT NULL,
    lastcreated bigint CONSTRAINT platformiocoarserollups_lastcreated_not_null NOT NULL,
    firstcounters double precision[] CONSTRAINT platformiocoarserollups_firstcounters_not_null NOT NULL,
    lastcounters double precision[] CONSTRAINT platformiocoarserollups_lastcounters_not_null NOT NULL,
    counterdeltas double precision[] CONSTRAINT platformiocoarserollups_counterdeltas_not_null NOT NULL,
    counterdurations bigint[] CONSTRAINT platformiocoarserollups_counterdurations_not_null NOT NULL,
    blockreadbytes double precision,
    blockwritebytes double precision,
    readcount integer CONSTRAINT platformiocoarserollups_readcount_not_null NOT NULL,
    writecount integer CONSTRAINT platformiocoarserollups_writecount_not_null NOT NULL
)
WITH (autovacuum_vacuum_scale_factor='0.05', autovacuum_vacuum_threshold='1000');

CREATE TABLE platformiorollups (
    sourceid bigint NOT NULL,
    containerid text NOT NULL COLLATE pg_catalog."C",
    created bigint NOT NULL,
    lastcreated bigint NOT NULL,
    firstcounters double precision[] NOT NULL,
    lastcounters double precision[] NOT NULL,
    counterdeltas double precision[] NOT NULL,
    counterdurations bigint[] NOT NULL,
    blockreadbytes double precision,
    blockwritebytes double precision,
    readcount integer NOT NULL,
    writecount integer NOT NULL
)
PARTITION BY RANGE (created);

CREATE TABLE platformiorollups_default (
    sourceid bigint CONSTRAINT platformiorollups_sourceid_not_null NOT NULL,
    containerid text CONSTRAINT platformiorollups_containerid_not_null NOT NULL COLLATE pg_catalog."C",
    created bigint CONSTRAINT platformiorollups_created_not_null NOT NULL,
    lastcreated bigint CONSTRAINT platformiorollups_lastcreated_not_null NOT NULL,
    firstcounters double precision[] CONSTRAINT platformiorollups_firstcounters_not_null NOT NULL,
    lastcounters double precision[] CONSTRAINT platformiorollups_lastcounters_not_null NOT NULL,
    counterdeltas double precision[] CONSTRAINT platformiorollups_counterdeltas_not_null NOT NULL,
    counterdurations bigint[] CONSTRAINT platformiorollups_counterdurations_not_null NOT NULL,
    blockreadbytes double precision,
    blockwritebytes double precision,
    readcount integer CONSTRAINT platformiorollups_readcount_not_null NOT NULL,
    writecount integer CONSTRAINT platformiorollups_writecount_not_null NOT NULL
)
WITH (autovacuum_vacuum_scale_factor='0.05', autovacuum_vacuum_threshold='1000');

CREATE TABLE platformnodeiostats (
    platformid uuid NOT NULL,
    nodeid text NOT NULL,
    created bigint NOT NULL,
    containerio jsonb NOT NULL
)
WITH (autovacuum_vacuum_scale_factor='0.05', autovacuum_vacuum_threshold='1000');

CREATE TABLE platformstats (
    id uuid NOT NULL,
    alertpending boolean DEFAULT false NOT NULL,
    cpuusage double precision NOT NULL,
    created bigint NOT NULL,
    disktotalbytes bigint,
    diskusage double precision,
    diskusedbytes bigint,
    memoryusage double precision NOT NULL,
    platformid uuid NOT NULL,
    rxbytes double precision NOT NULL,
    txbytes double precision NOT NULL,
    containerio jsonb
)
WITH (autovacuum_vacuum_scale_factor='0.05', autovacuum_vacuum_threshold='1000');

CREATE TABLE refreshtokens (
    id uuid NOT NULL,
    createdat timestamp with time zone NOT NULL,
    expiresat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    ipaddress text,
    lastseenat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    useragent text,
    userid uuid NOT NULL
);

CREATE TABLE registries (
    credentialid uuid,
    associationversion bigint DEFAULT 1 NOT NULL,
    rowversion bigint DEFAULT 1 NOT NULL,
    CONSTRAINT registry_settings CHECK (
        jsonb_typeof(configuration::jsonb)='object'
        AND configuration::jsonb - ARRAY['$type','nameSpace','ownerKind']::text[] = '{}'::jsonb
        AND coalesce(configuration->>'$type','') IN ('GitHub','DockerHub','Custom')
        AND (configuration->>'$type'<>'DockerHub' OR credentialid IS NOT NULL OR id='00000000-0000-0000-0000-000000000100')),
    id uuid NOT NULL,
    configuration json NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL,
    description text,
    name text NOT NULL,
    registryhost text NOT NULL,
    status text NOT NULL
);

CREATE TABLE resourceaccesses (
    id uuid NOT NULL,
    actorid uuid NOT NULL,
    permissionlevel integer NOT NULL,
    resourceid uuid NOT NULL,
    resourcetype integer NOT NULL,
    specificpermissions integer NOT NULL
);

CREATE TABLE resourcebindings (
    id uuid NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    kind text NOT NULL,
    name text NOT NULL,
    resourceid uuid,
    scope text NOT NULL,
    secretdeliverymode text,
    secretid uuid,
    targetpath text,
    updatedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    value text
);

CREATE TABLE resourcecopies (
    id uuid NOT NULL,
    actorid uuid NOT NULL,
    kind text NOT NULL,
    sourceid uuid NOT NULL,
    name text NOT NULL,
    platformid uuid NOT NULL,
    plan jsonb NOT NULL,
    status text DEFAULT 'Review'::text NOT NULL,
    destinationid uuid,
    message text,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    updatedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    CONSTRAINT resourcecopies_kind_check CHECK ((kind = ANY (ARRAY['Deployment'::text, 'Stack'::text, 'SwarmService'::text]))),
    CONSTRAINT resourcecopies_status_check CHECK ((status = ANY (ARRAY['Review'::text, 'Restoring'::text, 'Cancelling'::text, 'Succeeded'::text, 'Failed'::text, 'Cancelled'::text, 'Cleaning'::text, 'Cleaned'::text])))
);

CREATE TABLE resourcecopyrestores (
    copyid uuid NOT NULL,
    restoreid uuid NOT NULL,
    sourcevolume text NOT NULL,
    targetvolume text NOT NULL
);

CREATE TABLE resourcetags (
    resourcetype text NOT NULL,
    resourceid uuid NOT NULL,
    tagid uuid NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL
);

CREATE TABLE roles (
    id uuid NOT NULL,
    name text NOT NULL,
    roletype text NOT NULL
);

CREATE TABLE scriptexecutorreservations (
    attemptid uuid NOT NULL,
    runid uuid NOT NULL,
    daemonid character varying(256) NOT NULL,
    authorityid uuid NOT NULL,
    admissiongeneration bigint NOT NULL,
    agentid uuid NOT NULL,
    agenttype integer NOT NULL,
    endpoint text,
    cleanupconfirmed boolean DEFAULT false NOT NULL,
    lastcheckedat timestamp with time zone,
    CONSTRAINT scriptexecutorreservations_admissiongeneration_check CHECK ((admissiongeneration > 0))
);

CREATE TABLE scriptruns (
    id uuid NOT NULL,
    scriptid uuid NOT NULL,
    scriptname text NOT NULL,
    argsjson jsonb DEFAULT '{}'::jsonb NOT NULL,
    codehash text NOT NULL,
    codesnapshot text NOT NULL,
    durationms bigint,
    errormessage text,
    exitcode integer,
    finishedat timestamp with time zone,
    logs text,
    queuedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    runasactorid uuid NOT NULL,
    startedat timestamp with time zone,
    status text NOT NULL,
    timeoutseconds integer NOT NULL,
    trigger text NOT NULL,
    triggeredbyactorid uuid,
    cancelrequested boolean DEFAULT false NOT NULL,
    executor jsonb DEFAULT '{"kind": "Core"}'::jsonb NOT NULL,
    attemptid uuid,
    executorid uuid,
    nexteligibleat timestamp with time zone
);

CREATE TABLE scripts (
    id uuid NOT NULL,
    alertonfailure boolean NOT NULL,
    code text NOT NULL,
    controlstartedat bigint,
    controlstate text DEFAULT 'Idle'::text NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL,
    currentrunid uuid,
    defaultargsjson jsonb DEFAULT '{}'::jsonb NOT NULL,
    description text,
    enabled boolean NOT NULL,
    lastscheduledrunat timestamp with time zone,
    name text NOT NULL,
    rowversion bigint DEFAULT 0 NOT NULL,
    runasactorid uuid NOT NULL,
    schedulecron text,
    scheduleenabled boolean NOT NULL,
    scheduletimezone text NOT NULL,
    timeoutseconds integer NOT NULL,
    updatedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    webhook jsonb,
    executor jsonb DEFAULT '{"kind": "Core"}'::jsonb NOT NULL
);

CREATE TABLE secretdefinitions (
    id uuid NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    externalkey text,
    externalpath text,
    externalversion integer,
    name text NOT NULL,
    providerid uuid,
    providertype text NOT NULL,
    updatedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL
);

CREATE TABLE secretproviders (
    id uuid NOT NULL,
    configuration text NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    name text NOT NULL,
    providertype text NOT NULL,
    updatedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL
);

CREATE TABLE secretusegrants (
    secretid uuid NOT NULL,
    scope text NOT NULL,
    resourceid uuid NOT NULL,
    CONSTRAINT secretusegrants_scope_check CHECK ((scope = ANY (ARRAY['Global'::text, 'Creator'::text, 'Stack'::text, 'Deployment'::text, 'SwarmService'::text, 'Build'::text, 'BackupRepository'::text])))
);

CREATE TABLE stackswarmnamespacereservations (
    stackid uuid NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    namespace text NOT NULL,
    platformid uuid NOT NULL,
    applyingreleaseid uuid,
    importedownerid uuid,
    importedcontainers text[] DEFAULT '{}'::text[] NOT NULL,
    verifiednetworks text[] DEFAULT '{}'::text[] NOT NULL,
    importedservices text[] DEFAULT '{}'::text[] NOT NULL
);

CREATE TABLE swarmservices (
    id uuid NOT NULL,
    updatecheckid uuid,
    appliedimagedigest text,
    attemptedat timestamp with time zone,
    autoupdatestate_currentdigest text,
    autoupdatestate_lastcheckedat timestamp with time zone,
    autoupdatestate_lasterror text,
    autoupdatestate_remotedigest text,
    autoupdatestate_status text,
    basedockerversion bigint,
    completedat timestamp with time zone,
    controlstartedat bigint,
    controlstate text DEFAULT 'Idle'::text NOT NULL,
    controltriggeredby uuid,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL,
    description text,
    desiredspechash text NOT NULL,
    dockername text NOT NULL,
    dockerserviceid text,
    dockerversionindex bigint,
    expectedforceupdate bigint,
    health text NOT NULL,
    lastapplieddesiredspechash text,
    lastappliedruntimehash text,
    name text NOT NULL,
    observeddockerversion bigint,
    operationactorid uuid,
    operationclusterid text,
    operationid uuid,
    operationkind text,
    operationstate text,
    platformid uuid NOT NULL,
    preparedat timestamp with time zone,
    resultcode text,
    resultmessage text,
    rowversion bigint DEFAULT 0 NOT NULL,
    spec jsonb NOT NULL,
    synchronizationstate text NOT NULL,
    targetdesiredspechash text,
    targetrowversion bigint,
    targetruntimehash text,
    updatedat timestamp with time zone NOT NULL,
    warnings jsonb,
    lastappliedspec jsonb,
    applyingbindings jsonb,
    lastappliedbindings jsonb,
    CONSTRAINT "CK_SwarmServices_CanceledOperation" CHECK (((operationstate <> 'Canceled'::text) OR ((attemptedat IS NULL) AND (completedat IS NOT NULL)))),
    CONSTRAINT "CK_SwarmServices_OperationFields" CHECK ((((operationid IS NULL) AND (operationkind IS NULL) AND (operationstate IS NULL) AND (basedockerversion IS NULL) AND (targetdesiredspechash IS NULL) AND (targetruntimehash IS NULL) AND (targetrowversion IS NULL) AND (expectedforceupdate IS NULL) AND (preparedat IS NULL) AND (attemptedat IS NULL) AND (completedat IS NULL) AND (observeddockerversion IS NULL) AND (resultcode IS NULL) AND (warnings IS NULL) AND (resultmessage IS NULL) AND (operationclusterid IS NULL) AND (operationactorid IS NULL)) OR ((operationid IS NOT NULL) AND (operationkind IS NOT NULL) AND (operationstate IS NOT NULL) AND (targetdesiredspechash IS NOT NULL) AND (targetrowversion IS NOT NULL) AND (preparedat IS NOT NULL) AND (operationclusterid IS NOT NULL) AND (operationactorid IS NOT NULL))))
);

CREATE TABLE workloadsecuritychecks (
    id uuid NOT NULL,
    platformid uuid NOT NULL,
    deploymentid uuid,
    stackid uuid,
    swarmserviceid uuid,
    generation bigint DEFAULT 1 NOT NULL,
    acknowledged bigint DEFAULT 0 NOT NULL,
    dueat timestamp with time zone DEFAULT now() NOT NULL,
    attempt uuid,
    manual boolean DEFAULT false NOT NULL,
    lastattemptat timestamp with time zone,
    completedat timestamp with time zone,
    observedat timestamp with time zone,
    revision bigint,
    outcome text DEFAULT 'Pending'::text NOT NULL,
    failures integer DEFAULT 0 NOT NULL,
    findings text[] DEFAULT '{}'::text[] NOT NULL,
    truncated boolean DEFAULT false NOT NULL,
    validuntil timestamp with time zone,
    continuation jsonb,
    bindinghash text,
    securityhash text,
    previouslybound boolean DEFAULT false NOT NULL,
    attemptissue text,
    CONSTRAINT workloadsecuritychecks_check CHECK (((num_nonnulls(deploymentid, stackid, swarmserviceid) = 1) AND (id = COALESCE(deploymentid, stackid, swarmserviceid))))
);

-- Views

CREATE VIEW security_workloads AS
 SELECT d.id,
    d.name,
    d.platformid,
    1 AS kind,
    (d.controlstate = 'Processing'::text) AS busy,
    ((d.status = ANY (ARRAY['Created'::text, 'Pending'::text])) AND (NOT (EXISTS ( SELECT
           FROM workloadsecuritychecks c
          WHERE ((c.id = d.id) AND c.previouslybound)))) AND (NOT (EXISTS ( SELECT
           FROM containers c
          WHERE (c.deploymentid = d.id))))) AS draft
   FROM deployments d
UNION ALL
 SELECT s.id,
    s.name,
    COALESCE(n.platformid, s.healthappliedplatformid, r.platformid) AS platformid,
    2 AS kind,
    (s.controlstate = 'Processing'::text) AS busy,
    ((n.stackid IS NULL) AND (s.healthappliedplatformid IS NULL) AND (r.status = ANY (ARRAY['Created'::text, 'Pending'::text]))) AS draft
   FROM ((stacks s
     LEFT JOIN stackreleases r ON ((r.id = s.currentstackreleaseid)))
     LEFT JOIN LATERAL ( SELECT n_1.platformid,
            n_1.stackid
           FROM stackswarmnamespacereservations n_1
          WHERE ((n_1.stackid = s.id) AND (n_1.applyingreleaseid IS NULL))
          ORDER BY n_1.createdat
         LIMIT 1) n ON (true))
  WHERE (COALESCE(n.platformid, s.healthappliedplatformid, r.platformid) IS NOT NULL)
UNION ALL
 SELECT s.id,
    s.name,
    s.platformid,
    20 AS kind,
    (s.controlstate = 'Processing'::text) AS busy,
    ((s.dockerserviceid IS NULL) AND (s.attemptedat IS NULL) AND (s.completedat IS NULL)) AS draft
   FROM swarmservices s;

-- Tables

CREATE TABLE serviceaccounts (
    id uuid NOT NULL,
    actorid uuid NOT NULL,
    archivedatutc timestamp with time zone,
    createdat timestamp with time zone NOT NULL,
    createdbyactorid uuid NOT NULL,
    description text,
    name text NOT NULL,
    updatedat timestamp with time zone NOT NULL
);

CREATE TABLE serviceaccounttokens (
    id uuid NOT NULL,
    createdatutc timestamp with time zone NOT NULL,
    createdbyactorid uuid NOT NULL,
    expiresatutc timestamp with time zone,
    lastusedatutc timestamp with time zone,
    name text NOT NULL,
    revokedatutc timestamp with time zone,
    revokedbyactorid uuid,
    secrethash bytea NOT NULL,
    serviceaccountid uuid NOT NULL,
    CONSTRAINT "CK_ServiceAccountTokens_Expiration" CHECK (((expiresatutc IS NULL) OR (expiresatutc > createdatutc))),
    CONSTRAINT "CK_ServiceAccountTokens_SecretHashLength" CHECK ((octet_length(secrethash) = 32))
);

CREATE TABLE stackfileaudit (
    id uuid NOT NULL,
    stackid uuid NOT NULL,
    filesetid uuid,
    actorid uuid NOT NULL,
    action text NOT NULL,
    paths text[] NOT NULL,
    createdat timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT stackfileaudit_action_check CHECK ((action = ANY (ARRAY['Save'::text, 'Reveal'::text, 'Download'::text])))
);

CREATE TABLE stackfilerevisions (
    stackid uuid NOT NULL,
    id uuid NOT NULL,
    kind text NOT NULL,
    encryptedcontent text NOT NULL,
    createdbyactorid uuid NOT NULL,
    createdat timestamp with time zone DEFAULT now() NOT NULL,
    encryptedbindings text,
    CONSTRAINT stackfilerevisions_kind_check CHECK ((kind = ANY (ARRAY['Environment'::text, 'Config'::text])))
);

CREATE TABLE stackfilesets (
    stackid uuid NOT NULL,
    id uuid NOT NULL,
    files jsonb NOT NULL,
    createdbyactorid uuid NOT NULL,
    createdat timestamp with time zone DEFAULT now() NOT NULL,
    claimed boolean DEFAULT false NOT NULL,
    CONSTRAINT stackfilesets_files_check CHECK ((jsonb_typeof(files) = 'array'::text))
);

CREATE TABLE stackreleaseswarmresources (
    id uuid NOT NULL,
    composeresourcename text NOT NULL,
    dockerresourceid text NOT NULL,
    dockerresourcename text NOT NULL,
    kind text NOT NULL,
    mounts json NOT NULL,
    platformid uuid NOT NULL,
    stackreleaseid uuid NOT NULL
);

CREATE TABLE stackreleasevolumebindings (
    id uuid NOT NULL,
    composevolumename text,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    isanonymous boolean DEFAULT false NOT NULL,
    isexternal boolean DEFAULT false NOT NULL,
    platformid uuid NOT NULL,
    stackreleaseid uuid NOT NULL,
    volumename text NOT NULL
);

CREATE TABLE stackwebhookdeployqueue (
    id uuid NOT NULL,
    attempts integer NOT NULL,
    availableat timestamp with time zone NOT NULL,
    branch text NOT NULL,
    dispatchedcommitsha text,
    expectedspecfingerprint text NOT NULL,
    expectedstackreleaseid uuid NOT NULL,
    gitrepositoryid uuid NOT NULL,
    lasterror text,
    queuedat timestamp with time zone NOT NULL,
    stackid uuid NOT NULL,
    startedat timestamp with time zone,
    status text NOT NULL,
    resolvedcommitsha text,
    comparepaths boolean DEFAULT false NOT NULL
);

CREATE TABLE statisticsowners (
    id bigint NOT NULL,
    sourceid bigint NOT NULL,
    kind text NOT NULL,
    deploymentid uuid,
    stackid uuid,
    servicestackid uuid,
    swarmserviceid uuid,
    dockerserviceid text,
    dockertaskid text,
    servicename text NOT NULL,
    replicakey text NOT NULL,
    CONSTRAINT statisticsowners_kind_check CHECK ((kind = ANY (ARRAY['Workload'::text, 'Service'::text])))
);

-- Sequences

ALTER TABLE statisticsowners ALTER COLUMN id ADD GENERATED ALWAYS AS IDENTITY (
    SEQUENCE NAME statisticsowners_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1
);

-- Tables

CREATE TABLE statisticsrollups_default (
    sourceid bigint CONSTRAINT statisticsrollups_sourceid_not_null NOT NULL,
    ownerid bigint,
    created bigint CONSTRAINT statisticsrollups_created_not_null NOT NULL,
    cpuusage double precision CONSTRAINT statisticsrollups_cpuusage_not_null NOT NULL,
    memoryactive double precision CONSTRAINT statisticsrollups_memoryactive_not_null NOT NULL,
    memorycache double precision CONSTRAINT statisticsrollups_memorycache_not_null NOT NULL,
    memorylimit double precision CONSTRAINT statisticsrollups_memorylimit_not_null NOT NULL,
    rxbytes double precision CONSTRAINT statisticsrollups_rxbytes_not_null NOT NULL,
    txbytes double precision CONSTRAINT statisticsrollups_txbytes_not_null NOT NULL,
    blockreadbytes double precision,
    blockwritebytes double precision,
    samplecount integer CONSTRAINT statisticsrollups_samplecount_not_null NOT NULL,
    readcount integer CONSTRAINT statisticsrollups_readcount_not_null NOT NULL,
    writecount integer CONSTRAINT statisticsrollups_writecount_not_null NOT NULL,
    lastcreated bigint CONSTRAINT statisticsrollups_lastcreated_not_null NOT NULL,
    firstcounters double precision[] CONSTRAINT statisticsrollups_firstcounters_not_null NOT NULL,
    lastcounters double precision[] CONSTRAINT statisticsrollups_lastcounters_not_null NOT NULL,
    counterdeltas double precision[] CONSTRAINT statisticsrollups_counterdeltas_not_null NOT NULL,
    counterdurations bigint[] CONSTRAINT statisticsrollups_counterdurations_not_null NOT NULL,
    peaks double precision[] CONSTRAINT statisticsrollups_peaks_not_null NOT NULL,
    memoryactivecache double precision,
    CONSTRAINT statisticsrollups_samplecount_check CHECK ((samplecount > 0))
)
WITH (autovacuum_vacuum_scale_factor='0.05', autovacuum_vacuum_threshold='1000');

CREATE TABLE statisticssamples_default (
    sourceid bigint CONSTRAINT statisticssamples_sourceid_not_null NOT NULL,
    ownerid bigint,
    created bigint CONSTRAINT statisticssamples_created_not_null NOT NULL,
    cpuusage double precision CONSTRAINT statisticssamples_cpuusage_not_null NOT NULL,
    memoryactive double precision CONSTRAINT statisticssamples_memoryactive_not_null NOT NULL,
    memorycache double precision CONSTRAINT statisticssamples_memorycache_not_null NOT NULL,
    memorylimit double precision CONSTRAINT statisticssamples_memorylimit_not_null NOT NULL,
    rxbytes double precision CONSTRAINT statisticssamples_rxbytes_not_null NOT NULL,
    txbytes double precision CONSTRAINT statisticssamples_txbytes_not_null NOT NULL,
    blockreadbytes double precision,
    blockwritebytes double precision,
    memoryactivecache double precision
)
WITH (autovacuum_vacuum_scale_factor='0.05', autovacuum_vacuum_threshold='1000');

-- Sequences

ALTER TABLE statisticssources ALTER COLUMN id ADD GENERATED ALWAYS AS IDENTITY (
    SEQUENCE NAME statisticssources_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1
);

-- Tables

CREATE TABLE swarmconfigprojections (
    platformid uuid NOT NULL,
    dockerconfigid text NOT NULL,
    dockercreatedat timestamp with time zone,
    dockerupdatedat timestamp with time zone,
    isstale boolean DEFAULT false NOT NULL,
    labels jsonb NOT NULL,
    name text NOT NULL,
    observedat timestamp with time zone NOT NULL,
    servicenames jsonb NOT NULL,
    templatingdriver text,
    versionindex bigint NOT NULL
);

CREATE TABLE swarmnetworkprojections (
    platformid uuid NOT NULL,
    dockernetworkid text NOT NULL,
    dockercreatedat timestamp with time zone,
    driver text NOT NULL,
    enableipv6 boolean NOT NULL,
    isattachable boolean NOT NULL,
    isencrypted boolean NOT NULL,
    isingress boolean NOT NULL,
    isinternal boolean NOT NULL,
    isstale boolean DEFAULT false NOT NULL,
    labels jsonb NOT NULL,
    name text NOT NULL,
    observedat timestamp with time zone NOT NULL,
    scope text NOT NULL,
    servicenames jsonb NOT NULL,
    subnets jsonb NOT NULL
);

CREATE TABLE swarmnodeagentbootstraps (
    id uuid NOT NULL,
    clusterid text NOT NULL,
    createdatutc timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL,
    dockersecretid text,
    dockersecretname text NOT NULL,
    expiresatutc timestamp with time zone NOT NULL,
    platformid uuid NOT NULL,
    revokedatutc timestamp with time zone,
    tokenhash text NOT NULL,
    updatedatutc timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    version integer NOT NULL
);

CREATE TABLE swarmnodeagentinstallations (
    platformid uuid NOT NULL,
    agentimagedigest text NOT NULL,
    agentimagereference text NOT NULL,
    clusterid text NOT NULL,
    createdatutc timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    desiredstate text NOT NULL,
    dockercaconfigid text,
    dockercaconfigname text,
    dockerserviceid text,
    dockerservicename text NOT NULL,
    managerdockerdaemonid text NOT NULL,
    managerdockernodeid text NOT NULL,
    operationactorid uuid,
    operationerror text,
    operationid uuid,
    operationkind text,
    operationstartedatutc timestamp with time zone,
    operationstate text,
    updatedatutc timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL
);

CREATE TABLE swarmnodeimageprojections (
    id uuid NOT NULL,
    contentidentity text NOT NULL,
    dockerimageid text NOT NULL,
    dockernodeid text NOT NULL,
    isstale boolean DEFAULT false NOT NULL,
    observedat timestamp with time zone NOT NULL,
    platformid uuid NOT NULL,
    resource jsonb NOT NULL
);

CREATE TABLE swarmnodenetworkprojections (
    platformid uuid NOT NULL,
    dockernodeid text NOT NULL,
    dockernetworkid text NOT NULL,
    isstale boolean DEFAULT false NOT NULL,
    observedat timestamp with time zone NOT NULL,
    resource jsonb NOT NULL
);

CREATE TABLE swarmnodeprojections (
    platformid uuid NOT NULL,
    dockernodeid text NOT NULL,
    address text NOT NULL,
    architecture text NOT NULL,
    availability text NOT NULL,
    desiredtaskcount integer NOT NULL,
    dockercreatedat timestamp with time zone,
    dockerupdatedat timestamp with time zone,
    engineversion text NOT NULL,
    hostname text NOT NULL,
    isleader boolean NOT NULL,
    isstale boolean DEFAULT false NOT NULL,
    labels jsonb NOT NULL,
    observedat timestamp with time zone NOT NULL,
    operatingsystem text NOT NULL,
    reachability text NOT NULL,
    role text NOT NULL,
    runningtaskcount integer NOT NULL,
    status text NOT NULL,
    statusmessage text,
    versionindex bigint NOT NULL
);

CREATE TABLE swarmnoderuntimeprojectionstates (
    platformid uuid NOT NULL,
    dockernodeid text NOT NULL,
    agentversion text,
    dockerversion text,
    isstale boolean DEFAULT true NOT NULL,
    lasteventgapat timestamp with time zone,
    lasteventstreamconnectedat timestamp with time zone,
    laststatssampleat timestamp with time zone,
    lastsuccessfulreconciliationat timestamp with time zone,
    reconciliationcompletedat timestamp with time zone,
    reconciliationgeneration bigint DEFAULT 0 CONSTRAINT swarmnoderuntimeprojectionsta_reconciliationgeneration_not_null NOT NULL,
    reconciliationstartedat timestamp with time zone,
    stalereason text,
    stalesince timestamp with time zone,
    hostupdates jsonb
);

CREATE TABLE swarmnodevolumeprojections (
    platformid uuid NOT NULL,
    dockernodeid text NOT NULL,
    volumename text NOT NULL,
    isstale boolean DEFAULT false NOT NULL,
    observedat timestamp with time zone NOT NULL,
    resource jsonb NOT NULL
);

CREATE TABLE swarmsecretprojections (
    platformid uuid NOT NULL,
    dockersecretid text NOT NULL,
    dockercreatedat timestamp with time zone,
    dockerupdatedat timestamp with time zone,
    driver text,
    isstale boolean DEFAULT false NOT NULL,
    labels jsonb NOT NULL,
    name text NOT NULL,
    observedat timestamp with time zone NOT NULL,
    servicenames jsonb NOT NULL,
    versionindex bigint NOT NULL
);

CREATE TABLE swarmserviceprojections (
    platformid uuid NOT NULL,
    dockerserviceid text NOT NULL,
    configids jsonb NOT NULL,
    desiredtaskcount integer NOT NULL,
    dockercreatedat timestamp with time zone,
    dockerstacknamespace text,
    dockerupdatedat timestamp with time zone,
    forceupdate bigint DEFAULT 0 NOT NULL,
    image text NOT NULL,
    isstale boolean DEFAULT false NOT NULL,
    labels jsonb NOT NULL,
    liveruntimehash text,
    mode text NOT NULL,
    name text NOT NULL,
    networkids jsonb NOT NULL,
    observedat timestamp with time zone NOT NULL,
    ownership text DEFAULT 'Unmanaged'::text NOT NULL,
    ownershipdiagnostic text,
    ports jsonb NOT NULL,
    runningtaskcount integer NOT NULL,
    secretids jsonb NOT NULL,
    stackid uuid,
    swarmserviceid uuid,
    updatemessage text,
    updatestate text NOT NULL,
    versionindex bigint NOT NULL
);

-- Views

CREATE VIEW swarmservicestats AS
 SELECT src.platformid,
    o.dockerserviceid,
    o.dockertaskid,
    o.servicename,
    o.servicestackid AS stackid,
    o.swarmserviceid,
    o.replicakey AS taskkey,
    s.created,
    s.cpuusage,
    s.memoryactive,
    s.memorycache,
    s.memorylimit,
    s.rxbytes,
    s.txbytes,
    s.blockreadbytes,
    s.blockwritebytes,
    s.samplecount,
    s.readcount,
    s.writecount,
    s.lastcreated,
    s.firstcounters,
    s.lastcounters,
    s.counterdeltas,
    s.counterdurations,
    s.peaks,
    s.memoryactivecache
   FROM ((statisticsobservations s
     JOIN statisticssources src ON ((src.id = s.sourceid)))
     JOIN statisticsowners o ON (((o.id = s.ownerid) AND (o.kind = 'Service'::text))));

-- Tables

CREATE TABLE swarmtaskprojections (
    platformid uuid NOT NULL,
    dockertaskid text NOT NULL,
    desiredstate text NOT NULL,
    dockercontainerid text,
    dockercreatedat timestamp with time zone,
    dockernodeid text NOT NULL,
    dockerserviceid text NOT NULL,
    dockerupdatedat timestamp with time zone,
    error text,
    image text NOT NULL,
    isstale boolean DEFAULT false NOT NULL,
    name text NOT NULL,
    nodehostname text NOT NULL,
    observedat timestamp with time zone NOT NULL,
    ports jsonb NOT NULL,
    servicename text NOT NULL,
    slot integer,
    state text NOT NULL,
    statusmessage text,
    statustimestamp timestamp with time zone,
    versionindex bigint NOT NULL
);

CREATE TABLE tags (
    id uuid NOT NULL,
    color text NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL,
    name text NOT NULL,
    normalizedname text NOT NULL,
    updatedat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL
);

CREATE TABLE teams (
    id uuid NOT NULL,
    actorid uuid NOT NULL,
    name text NOT NULL
);

CREATE TABLE updatescheduleruns (
    id uuid NOT NULL,
    minute timestamp with time zone NOT NULL,
    revision bigint DEFAULT 0 NOT NULL,
    run jsonb NOT NULL,
    finished boolean DEFAULT false NOT NULL,
    CONSTRAINT updatescheduleruns_revision_check CHECK ((revision >= 0))
);

CREATE TABLE usermfarecoverycodes (
    id uuid NOT NULL,
    codehash text NOT NULL,
    createdat timestamp with time zone NOT NULL,
    usedat timestamp with time zone,
    userid uuid NOT NULL
);

CREATE TABLE usermfasettings (
    userid uuid NOT NULL,
    createdat timestamp with time zone NOT NULL,
    enabledat timestamp with time zone NOT NULL,
    lastacceptedtimestep bigint,
    protectedtotpsecret text NOT NULL
);

CREATE TABLE userpreferences (
    userid uuid NOT NULL,
    themecolor text DEFAULT 'Blue'::text NOT NULL,
    font text DEFAULT 'Geist'::text NOT NULL,
    radius text DEFAULT 'Small'::text NOT NULL,
    contentlayout text DEFAULT 'Full'::text NOT NULL,
    density text DEFAULT 'Compact'::text NOT NULL,
    datetimeformat text NOT NULL,
    datedisplay text DEFAULT 'Relative'::text NOT NULL,
    theme text NOT NULL,
    timezone text NOT NULL,
    updatedat timestamp with time zone NOT NULL
);

CREATE TABLE users (
    id uuid NOT NULL,
    actorid uuid NOT NULL,
    createdat timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    createdbyactorid uuid NOT NULL,
    email text,
    name text NOT NULL,
    password text
);

-- Views

CREATE VIEW workload_security_deadlines AS
 SELECT c.id,
    c.platformid,
    c.dueat
   FROM ((workloadsecuritychecks c
     JOIN platforms p ON ((p.id = c.platformid)))
     JOIN security_workloads w ON (((w.id = c.id) AND (w.platformid = c.platformid))))
  WHERE ((p.status = 'Online'::text) AND ((p.platformdescriptor ->> '$type'::text) = ANY (ARRAY['Docker'::text, 'DockerStandalone'::text, 'DockerSwarm'::text])) AND ((p.workloadpolicy ->> 'mode'::text) <> 'Disabled'::text) AND (NOT COALESCE(w.draft, false)) AND (NOT COALESCE(w.busy, false)))
UNION ALL
 SELECT w.id,
    w.platformid,
    now() AS dueat
   FROM (security_workloads w
     JOIN platforms p ON ((p.id = w.platformid)))
  WHERE ((p.status = 'Online'::text) AND ((p.platformdescriptor ->> '$type'::text) = ANY (ARRAY['Docker'::text, 'DockerStandalone'::text, 'DockerSwarm'::text])) AND ((p.workloadpolicy ->> 'mode'::text) <> 'Disabled'::text) AND (NOT COALESCE(w.draft, false)) AND (NOT COALESCE(w.busy, false)) AND (NOT (EXISTS ( SELECT
           FROM workloadsecuritychecks c
          WHERE ((c.id = w.id) AND (c.platformid = w.platformid))))));

-- Tables

CREATE TABLE workloadassessments (
    platformid uuid NOT NULL,
    deploymentid uuid,
    stackid uuid,
    swarmserviceid uuid,
    policyrevision bigint NOT NULL,
    evaluatedat timestamp with time zone NOT NULL,
    findings text[] NOT NULL,
    complete boolean DEFAULT true NOT NULL,
    findingservices jsonb DEFAULT '{}'::jsonb NOT NULL,
    CONSTRAINT workloadassessments_check CHECK ((num_nonnulls(deploymentid, stackid, swarmserviceid) = 1)),
    CONSTRAINT workloadassessments_findings_check CHECK ((cardinality(findings) <= 64))
);

CREATE TABLE workloadconfigfiles (
    id uuid NOT NULL,
    deploymentid uuid,
    swarmserviceid uuid,
    content text NOT NULL,
    bindings jsonb DEFAULT '[]'::jsonb NOT NULL,
    claimed boolean DEFAULT false NOT NULL,
    CONSTRAINT workloadconfigfiles_bindings_check CHECK ((jsonb_typeof(bindings) = 'array'::text)),
    CONSTRAINT workloadconfigfiles_check CHECK ((num_nonnulls(deploymentid, swarmserviceid) = 1)),
    CONSTRAINT workloadconfigfiles_content_check CHECK ((octet_length(content) <= 512000))
);

CREATE TABLE workloadsecurityoverrides (
    id uuid NOT NULL,
    platformid uuid NOT NULL,
    deploymentid uuid,
    stackid uuid,
    swarmserviceid uuid,
    settings jsonb NOT NULL,
    CONSTRAINT workloadsecurityoverrides_check CHECK (((num_nonnulls(deploymentid, stackid, swarmserviceid) = 1) AND (id = COALESCE(deploymentid, stackid, swarmserviceid)))),
    CONSTRAINT workloadsecurityoverrides_settings_check CHECK (((jsonb_typeof(settings) = 'object'::text) AND (settings <> '{}'::jsonb)))
);

-- Views

CREATE VIEW workloadstats AS
 SELECT src.platformid,
    o.deploymentid,
    o.stackid,
    o.servicename,
    o.replicakey,
    src.containerid,
    s.created,
    s.cpuusage,
    s.memoryactive,
    s.memorycache,
    s.memorylimit,
    s.rxbytes,
    s.txbytes,
    s.blockreadbytes,
    s.blockwritebytes,
    s.samplecount,
    s.readcount,
    s.writecount,
    s.lastcreated,
    s.firstcounters,
    s.lastcounters,
    s.counterdeltas,
    s.counterdurations,
    s.peaks,
    s.memoryactivecache
   FROM ((statisticsobservations s
     JOIN statisticssources src ON ((src.id = s.sourceid)))
     JOIN statisticsowners o ON (((o.id = s.ownerid) AND (o.kind = 'Workload'::text))));

CREATE FUNCTION statistics_source(p uuid, c uuid, t text) RETURNS bigint
    LANGUAGE plpgsql
    AS $$
DECLARE existing_source statisticssources; result bigint;
BEGIN
    SELECT * INTO existing_source FROM statisticssources
    WHERE platformid=p AND ((c IS NOT NULL AND containerid=c) OR (t IS NOT NULL AND dockertaskid=t))
    ORDER BY (dockertaskid IS NOT DISTINCT FROM t) DESC LIMIT 1;
    IF FOUND THEN
        -- Host/node inventory can keep two projections of one task during a
        -- same-cluster manager handover. Validate its physical identity against
        -- the persisted Task before attaching the current projection. Deleted
        -- projections can be rediscovered under the same checks. A former host's
        -- NULL node belongs to its already associated Task, not the manager in
        -- today's descriptor; the explicit node of a node projection must match.
        IF c IS NOT NULL AND existing_source.containerid IS NOT NULL AND c<>existing_source.containerid
            AND t IS NOT NULL AND t=existing_source.dockertaskid
            AND EXISTS (
                SELECT 1 FROM containers next
                JOIN platforms platform ON platform.id=next.platformid
                JOIN swarmtaskprojections task ON task.platformid=platform.id AND task.dockertaskid=t
                LEFT JOIN containers previous ON previous.id=existing_source.containerid
                WHERE next.id=c AND next.platformid=p
                    AND next.dockercontainerid=task.dockercontainerid
                    AND COALESCE(next.dockernodeid,platform.platformdescriptor->>'nodeID')=task.dockernodeid
                    AND (previous.id IS NULL OR (
                        previous.platformid=p AND previous.dockercontainerid=next.dockercontainerid
                        AND (previous.dockernodeid IS NULL OR previous.dockernodeid=task.dockernodeid)))
            ) THEN
            UPDATE statisticssources SET containerid=c WHERE id=existing_source.id;
            existing_source.containerid := c;
        END IF;
        IF (c IS NOT NULL AND existing_source.containerid IS NOT NULL AND c<>existing_source.containerid)
            THEN
            RAISE EXCEPTION 'Statistics physical identity changed';
        END IF;
        IF (c IS NOT NULL AND existing_source.containerid IS NULL) OR (t IS NOT NULL AND t IS DISTINCT FROM existing_source.dockertaskid) THEN
            UPDATE statisticssources SET containerid=COALESCE(containerid,c),dockertaskid=COALESCE(t,dockertaskid) WHERE id=existing_source.id;
        END IF;
        RETURN existing_source.id;
    END IF;
    INSERT INTO statisticssources(platformid,containerid,dockertaskid) VALUES(p,c,t) RETURNING id INTO result;
    RETURN result;
END;
$$;

CREATE FUNCTION statistics_capture_open(s bigint, captured bigint) RETURNS boolean
    LANGUAGE sql
    AS $$
    SELECT captured>=compacteduntil FROM statisticssources WHERE id=s
$$;

CREATE FUNCTION workload_binding_sources(workload text, owner_id uuid, keys text[]) RETURNS TABLE(id uuid, name text, kind text, scope text, value text, secretid uuid, secretdeliverymode text, targetpath text, allowed boolean, revision jsonb)
    LANGUAGE sql STABLE
    AS $$
    -- Keep the keyed global lookup indexable even with a generic plan. Only discovery
    -- passes NULL keys. Choose the winner before checking grants or reading metadata.
    WITH candidates AS (
        SELECT * FROM resourcebindings WHERE scope=workload AND resourceid=owner_id
          AND (keys IS NULL OR lower(name)=ANY(keys))
        UNION ALL
        SELECT * FROM resourcebindings WHERE scope='Global' AND resourceid IS NULL
          AND lower(name)=ANY(keys)
        UNION ALL
        SELECT * FROM resourcebindings WHERE scope='Global' AND resourceid IS NULL AND keys IS NULL
    ), winners AS (
        SELECT DISTINCT ON (lower(name)) * FROM candidates
        ORDER BY lower(name), (scope='Global'), createdat DESC, id DESC
    )
    SELECT b.id,b.name,b.kind,b.scope,b.value,b.secretid,b.secretdeliverymode,b.targetpath,
           b.secretid IS NULL OR EXISTS (
               SELECT 1 FROM secretusegrants g WHERE g.secretid=b.secretid
                 AND ((g.scope='Global' AND g.resourceid='00000000-0000-0000-0000-000000000000')
                      OR (g.scope=workload AND g.resourceid=owner_id))
           ),
           jsonb_build_object('id',b.id,'name',b.name,'secret',b.secretid,
               'delivery',b.secretdeliverymode,'target',b.targetpath,
               'variable',CASE WHEN b.kind='Variable' THEN encode(sha256(convert_to(b.value,'UTF8')),'hex') END,
               'rotation',extract(epoch FROM i.updatedat))
           || CASE WHEN d.providertype='VaultCompatibleKvV2' THEN
               jsonb_build_object('vault',encode(sha256(convert_to(jsonb_build_array(
                   d.providerid,
                   rtrim(btrim(coalesce(p.configuration::jsonb->>'Address',p.configuration::jsonb->>'address'), E' \t\n\r'), '/'),
                   regexp_replace(btrim(coalesce(p.configuration::jsonb->>'MountPath',p.configuration::jsonb->>'mountPath'),'/'), '/+', '/', 'g'),
                   regexp_replace(btrim(d.externalpath,'/'), '/+', '/', 'g'),
                   d.externalkey, d.externalversion
               )::text,'UTF8')),'hex'))
           ELSE '{}'::jsonb END
    FROM winners b
    LEFT JOIN secretdefinitions d ON d.id=b.secretid
    LEFT JOIN internalsecretvalues i ON i.secretid=b.secretid
    LEFT JOIN secretproviders p ON p.id=d.providerid
    ORDER BY lower(b.name)
$$;

CREATE FUNCTION workload_binding_status(workload text, owner_id uuid, baseline jsonb) RETURNS text
    LANGUAGE sql STABLE STRICT
    SET plan_cache_mode TO 'force_generic_plan'
    AS $$
    SELECT CASE WHEN baseline <> '{}'::jsonb THEN (
        SELECT CASE
            WHEN bool_or(
                (b.id IS NULL AND old.value ? 'source') OR NOT b.allowed OR
                (b.kind='Secret' AND (b.secretid IS NULL OR b.secretdeliverymode IS DISTINCT FROM 'EnvironmentVariable')) OR
                (old.value->>'linked' = 'true' AND (
                    old.value#>>'{source,id}' IS DISTINCT FROM b.id::text OR
                    old.value#>>'{source,secret}' IS DISTINCT FROM b.secretid::text
                ))
            ) THEN 'Missing'
            -- Ignore the old display metadata timestamp. Earlier Vault snapshots
            -- lack a selector digest and require one full redeployment.
            WHEN bool_or((old.value->'source') - 'definition' IS DISTINCT FROM b.revision) THEN 'Changed'
        END
        FROM jsonb_each(baseline) old
        LEFT JOIN workload_binding_sources(workload, owner_id, ARRAY(SELECT jsonb_object_keys(baseline))) b
            ON lower(b.name)=old.key
    ) END
$$;

-- Table attachments

ALTER TABLE ONLY platformgaugerollups ATTACH PARTITION platformgaugerollups_default DEFAULT;

ALTER TABLE ONLY platformiocoarserollups ATTACH PARTITION platformiocoarserollups_default DEFAULT;

ALTER TABLE ONLY platformiorollups ATTACH PARTITION platformiorollups_default DEFAULT;

ALTER TABLE ONLY statisticsrollups ATTACH PARTITION statisticsrollups_default DEFAULT;

ALTER TABLE ONLY statisticssamples ATTACH PARTITION statisticssamples_default DEFAULT;

-- Constraints

ALTER TABLE ONLY agentupdateoperations
    ADD CONSTRAINT agentupdateoperations_pkey PRIMARY KEY (id);

ALTER TABLE ONLY agentupdateoperations
    ADD CONSTRAINT agentupdateoperations_requestid_key UNIQUE (requestid);

ALTER TABLE ONLY agentupdatesettings
    ADD CONSTRAINT agentupdatesettings_pkey PRIMARY KEY (id);

ALTER TABLE ONLY alertobservationreceipts
    ADD CONSTRAINT alertobservationreceipts_pkey PRIMARY KEY (observationid, ruleid);

ALTER TABLE ONLY alertobservations
    ADD CONSTRAINT alertobservations_pkey PRIMARY KEY (id);

ALTER TABLE ONLY backupdatahelpers
    ADD CONSTRAINT backupdatahelpers_pkey PRIMARY KEY (operationid, name);

ALTER TABLE ONLY buildcompletionqueue
    ADD CONSTRAINT buildcompletionqueue_pkey PRIMARY KEY (id);

ALTER TABLE ONLY buildexecutorcleanupreceipts
    ADD CONSTRAINT buildexecutorcleanupreceipts_pkey PRIMARY KEY (attemptid);

ALTER TABLE ONLY buildexecutorreservations
    ADD CONSTRAINT buildexecutorreservations_pkey PRIMARY KEY (attemptid);

ALTER TABLE ONLY buildexecutorreservations
    ADD CONSTRAINT buildexecutorreservations_runid_key UNIQUE (runid);

ALTER TABLE ONLY buildexecutors
    ADD CONSTRAINT buildexecutors_pkey PRIMARY KEY (daemonid);

ALTER TABLE ONLY buildspecassignments
    ADD CONSTRAINT buildspecassignments_pkey PRIMARY KEY (ownertable, ownerid, referenceid);

ALTER TABLE ONLY containerhealthhistorycounters
    ADD CONSTRAINT containerhealthhistorycounters_pkey PRIMARY KEY (containerid);

ALTER TABLE ONLY containerhealthtransitions
    ADD CONSTRAINT containerhealthtransitions_pkey PRIMARY KEY (id);

ALTER TABLE ONLY containerpolicyfindings
    ADD CONSTRAINT containerpolicyfindings_pkey PRIMARY KEY (containerid);

ALTER TABLE ONLY dashboards
    ADD CONSTRAINT dashboards_pkey PRIMARY KEY (id);

ALTER TABLE ONLY dataexecutorreservations
    ADD CONSTRAINT dataexecutorreservations_pkey PRIMARY KEY (operationid);

ALTER TABLE ONLY hostupdatealertstates
    ADD CONSTRAINT hostupdatealertstates_pkey PRIMARY KEY (id);

ALTER TABLE ONLY hostupdatealertstates
    ADD CONSTRAINT hostupdatealertstates_platformid_nodeid_key UNIQUE (platformid, nodeid);

ALTER TABLE ONLY imageupdateobservations
    ADD CONSTRAINT imageupdateobservations_pkey PRIMARY KEY (imageid, reference, registrykey);

ALTER TABLE ONLY imageupdateregistrygeneration
    ADD CONSTRAINT imageupdateregistrygeneration_pkey PRIMARY KEY (singleton);

ALTER TABLE ONLY instancedashboarddefault
    ADD CONSTRAINT instancedashboarddefault_pkey PRIMARY KEY (singleton);

ALTER TABLE ONLY instancerestarts
    ADD CONSTRAINT instancerestarts_pkey PRIMARY KEY (id);

ALTER TABLE ONLY instanceupdatechecks
    ADD CONSTRAINT instanceupdatechecks_pkey PRIMARY KEY (id);

ALTER TABLE ONLY instanceupdatediscoveries
    ADD CONSTRAINT instanceupdatediscoveries_pkey PRIMARY KEY (instanceid, version);

ALTER TABLE ONLY instanceupdateeventreceipts
    ADD CONSTRAINT instanceupdateeventreceipts_pkey PRIMARY KEY (operationid, eventkey);

ALTER TABLE ONLY instanceupdateplans
    ADD CONSTRAINT instanceupdateplans_pkey PRIMARY KEY (id);

ALTER TABLE ONLY instanceupdates
    ADD CONSTRAINT instanceupdates_instanceid_idempotencykey_key UNIQUE (instanceid, idempotencykey);

ALTER TABLE ONLY instanceupdates
    ADD CONSTRAINT instanceupdates_pkey PRIMARY KEY (id);

ALTER TABLE ONLY stackswarmnamespacereservations
    ADD CONSTRAINT ix_stackswarmnamespacereservations_platform_namespace PRIMARY KEY (platformid, namespace);

ALTER TABLE ONLY jobdiagnosticbuckets
    ADD CONSTRAINT jobdiagnosticbuckets_pkey PRIMARY KEY (bootid, jobid, bucket);

ALTER TABLE ONLY jobdiagnosticevents
    ADD CONSTRAINT jobdiagnosticevents_pkey PRIMARY KEY (bootid, sequence);

ALTER TABLE ONLY jobdiagnosticsessions
    ADD CONSTRAINT jobdiagnosticsessions_pkey PRIMARY KEY (bootid);

ALTER TABLE ONLY personaldashboarddefaults
    ADD CONSTRAINT personaldashboarddefaults_pkey PRIMARY KEY (actorid);

ALTER TABLE ONLY activityevents
    ADD CONSTRAINT pk_activityevents PRIMARY KEY (id);

ALTER TABLE ONLY actorroles
    ADD CONSTRAINT pk_actorroles PRIMARY KEY (actorid, roleid);

ALTER TABLE ONLY actors
    ADD CONSTRAINT pk_actors PRIMARY KEY (id);

ALTER TABLE ONLY actorteammemberships
    ADD CONSTRAINT pk_actorteammemberships PRIMARY KEY (teamid, memberactorid);

ALTER TABLE ONLY alertchannels
    ADD CONSTRAINT pk_alertchannels PRIMARY KEY (id);

ALTER TABLE ONLY alertdeliveryoutbox
    ADD CONSTRAINT pk_alertdeliveryoutbox PRIMARY KEY (id);

ALTER TABLE ONLY alertevents
    ADD CONSTRAINT pk_alertevents PRIMARY KEY (id);

ALTER TABLE ONLY alertrulechannels
    ADD CONSTRAINT pk_alertrulechannels PRIMARY KEY (alertruleid, alertchannelid);

ALTER TABLE ONLY alertrules
    ADD CONSTRAINT pk_alertrules PRIMARY KEY (id);

ALTER TABLE ONLY alertrulestates
    ADD CONSTRAINT pk_alertrulestates PRIMARY KEY (alertruleid, resourceid);

ALTER TABLE ONLY backuppolicies
    ADD CONSTRAINT pk_backuppolicies PRIMARY KEY (id);

ALTER TABLE ONLY backuprepositories
    ADD CONSTRAINT pk_backuprepositories PRIMARY KEY (id);

ALTER TABLE ONLY backuprepositoryleases
    ADD CONSTRAINT pk_backuprepositoryleases PRIMARY KEY (backuprepositoryid);

ALTER TABLE ONLY backuprepositoryvalidations
    ADD CONSTRAINT pk_backuprepositoryvalidations PRIMARY KEY (id);

ALTER TABLE ONLY backuprestorerunlogs
    ADD CONSTRAINT pk_backuprestorerunlogs PRIMARY KEY (id);

ALTER TABLE ONLY backuprestoreruns
    ADD CONSTRAINT pk_backuprestoreruns PRIMARY KEY (id);

ALTER TABLE ONLY backuprunitems
    ADD CONSTRAINT pk_backuprunitems PRIMARY KEY (id);

ALTER TABLE ONLY backuprunlogs
    ADD CONSTRAINT pk_backuprunlogs PRIMARY KEY (id);

ALTER TABLE ONLY backupruns
    ADD CONSTRAINT pk_backupruns PRIMARY KEY (id);

ALTER TABLE ONLY backupsourceleases
    ADD CONSTRAINT pk_backupsourceleases PRIMARY KEY (sourcekey);

ALTER TABLE ONLY buildagentpools
    ADD CONSTRAINT pk_buildagentpools PRIMARY KEY (id);

ALTER TABLE ONLY buildprojects
    ADD CONSTRAINT pk_buildprojects PRIMARY KEY (id);

ALTER TABLE ONLY buildrunlogs
    ADD CONSTRAINT pk_buildrunlogs PRIMARY KEY (id);

ALTER TABLE ONLY buildruns
    ADD CONSTRAINT pk_buildruns PRIMARY KEY (id);

ALTER TABLE ONLY citadelinstanceidentity
    ADD CONSTRAINT pk_citadelinstanceidentity PRIMARY KEY (id);

ALTER TABLE ONLY containers
    ADD CONSTRAINT pk_containers PRIMARY KEY (id);

ALTER TABLE ONLY deployments
    ADD CONSTRAINT pk_deployments PRIMARY KEY (id);

ALTER TABLE ONLY edgeagentbindings
    ADD CONSTRAINT pk_edgeagentbindings PRIMARY KEY (id);

ALTER TABLE ONLY edgeagentenrollments
    ADD CONSTRAINT pk_edgeagentenrollments PRIMARY KEY (id);

ALTER TABLE ONLY credentials
    ADD CONSTRAINT pk_credentials PRIMARY KEY (id);

ALTER TABLE ONLY gitrepositories
    ADD CONSTRAINT pk_gitrepositories PRIMARY KEY (id);

ALTER TABLE ONLY gitrepositoryrefs
    ADD CONSTRAINT pk_gitrepositoryrefs PRIMARY KEY (id);

ALTER TABLE ONLY images
    ADD CONSTRAINT pk_images PRIMARY KEY (id);

ALTER TABLE ONLY installedlicenses
    ADD CONSTRAINT pk_installedlicenses PRIMARY KEY (id);

ALTER TABLE ONLY instancesetupstates
    ADD CONSTRAINT pk_instancesetupstates PRIMARY KEY (id);

ALTER TABLE ONLY internalsecretvalues
    ADD CONSTRAINT pk_internalsecretvalues PRIMARY KEY (secretid);

ALTER TABLE ONLY mfachallenges
    ADD CONSTRAINT pk_mfachallenges PRIMARY KEY (id);

ALTER TABLE ONLY mfasetupsessions
    ADD CONSTRAINT pk_mfasetupsessions PRIMARY KEY (id);

ALTER TABLE ONLY oidcexternallogins
    ADD CONSTRAINT pk_oidcexternallogins PRIMARY KEY (id);

ALTER TABLE ONLY oidcloginstates
    ADD CONSTRAINT pk_oidcloginstates PRIMARY KEY (id);

ALTER TABLE ONLY oidcproviders
    ADD CONSTRAINT pk_oidcproviders PRIMARY KEY (id);

ALTER TABLE ONLY permissions
    ADD CONSTRAINT pk_permissions PRIMARY KEY (id);

ALTER TABLE ONLY platforms
    ADD CONSTRAINT pk_platforms PRIMARY KEY (id);

ALTER TABLE ONLY platformstats
    ADD CONSTRAINT pk_platformstats PRIMARY KEY (id);

ALTER TABLE ONLY refreshtokens
    ADD CONSTRAINT pk_refreshtokens PRIMARY KEY (id);

ALTER TABLE ONLY registries
    ADD CONSTRAINT pk_registries PRIMARY KEY (id);

ALTER TABLE ONLY resourceaccesses
    ADD CONSTRAINT pk_resourceaccesses PRIMARY KEY (id);

ALTER TABLE ONLY resourcebindings
    ADD CONSTRAINT pk_resourcebindings PRIMARY KEY (id);

ALTER TABLE ONLY resourcetags
    ADD CONSTRAINT pk_resourcetags PRIMARY KEY (resourcetype, resourceid, tagid);

ALTER TABLE ONLY roles
    ADD CONSTRAINT pk_roles PRIMARY KEY (id);

ALTER TABLE ONLY scriptruns
    ADD CONSTRAINT pk_scriptruns PRIMARY KEY (id);

ALTER TABLE ONLY scripts
    ADD CONSTRAINT pk_scripts PRIMARY KEY (id);

ALTER TABLE ONLY secretdefinitions
    ADD CONSTRAINT pk_secretdefinitions PRIMARY KEY (id);

ALTER TABLE ONLY secretproviders
    ADD CONSTRAINT pk_secretproviders PRIMARY KEY (id);

ALTER TABLE ONLY serviceaccounts
    ADD CONSTRAINT pk_serviceaccounts PRIMARY KEY (id);

ALTER TABLE ONLY serviceaccounttokens
    ADD CONSTRAINT pk_serviceaccounttokens PRIMARY KEY (id);

ALTER TABLE ONLY stackreleases
    ADD CONSTRAINT pk_stackreleases PRIMARY KEY (id);

ALTER TABLE ONLY stackreleaseswarmresources
    ADD CONSTRAINT pk_stackreleaseswarmresources PRIMARY KEY (id);

ALTER TABLE ONLY stackreleasevolumebindings
    ADD CONSTRAINT pk_stackreleasevolumebindings PRIMARY KEY (id);

ALTER TABLE ONLY stacks
    ADD CONSTRAINT pk_stacks PRIMARY KEY (id);

ALTER TABLE ONLY stackwebhookdeployqueue
    ADD CONSTRAINT pk_stackwebhookdeployqueue PRIMARY KEY (id);

ALTER TABLE ONLY swarmconfigprojections
    ADD CONSTRAINT pk_swarmconfigprojections PRIMARY KEY (platformid, dockerconfigid);

ALTER TABLE ONLY swarmnetworkprojections
    ADD CONSTRAINT pk_swarmnetworkprojections PRIMARY KEY (platformid, dockernetworkid);

ALTER TABLE ONLY swarmnodeagentbootstraps
    ADD CONSTRAINT pk_swarmnodeagentbootstraps PRIMARY KEY (id);

ALTER TABLE ONLY swarmnodeagentinstallations
    ADD CONSTRAINT pk_swarmnodeagentinstallations PRIMARY KEY (platformid);

ALTER TABLE ONLY swarmnodeimageprojections
    ADD CONSTRAINT pk_swarmnodeimageprojections PRIMARY KEY (id);

ALTER TABLE ONLY swarmnodenetworkprojections
    ADD CONSTRAINT pk_swarmnodenetworkprojections PRIMARY KEY (platformid, dockernodeid, dockernetworkid);

ALTER TABLE ONLY swarmnodeprojections
    ADD CONSTRAINT pk_swarmnodeprojections PRIMARY KEY (platformid, dockernodeid);

ALTER TABLE ONLY swarmnoderuntimeprojectionstates
    ADD CONSTRAINT pk_swarmnoderuntimeprojectionstates PRIMARY KEY (platformid, dockernodeid);

ALTER TABLE ONLY swarmnodevolumeprojections
    ADD CONSTRAINT pk_swarmnodevolumeprojections PRIMARY KEY (platformid, dockernodeid, volumename);

ALTER TABLE ONLY swarmsecretprojections
    ADD CONSTRAINT pk_swarmsecretprojections PRIMARY KEY (platformid, dockersecretid);

ALTER TABLE ONLY swarmserviceprojections
    ADD CONSTRAINT pk_swarmserviceprojections PRIMARY KEY (platformid, dockerserviceid);

ALTER TABLE ONLY swarmservices
    ADD CONSTRAINT pk_swarmservices PRIMARY KEY (id);

ALTER TABLE ONLY swarmtaskprojections
    ADD CONSTRAINT pk_swarmtaskprojections PRIMARY KEY (platformid, dockertaskid);

ALTER TABLE ONLY tags
    ADD CONSTRAINT pk_tags PRIMARY KEY (id);

ALTER TABLE ONLY teams
    ADD CONSTRAINT pk_teams PRIMARY KEY (id);

ALTER TABLE ONLY usermfarecoverycodes
    ADD CONSTRAINT pk_usermfarecoverycodes PRIMARY KEY (id);

ALTER TABLE ONLY usermfasettings
    ADD CONSTRAINT pk_usermfasettings PRIMARY KEY (userid);

ALTER TABLE ONLY userpreferences
    ADD CONSTRAINT pk_userpreferences PRIMARY KEY (userid);

ALTER TABLE ONLY users
    ADD CONSTRAINT pk_users PRIMARY KEY (id);

ALTER TABLE ONLY platformgaugerollups
    ADD CONSTRAINT platformgaugerollups_pkey PRIMARY KEY (sourceid, created);

ALTER TABLE ONLY platformgaugerollups_default
    ADD CONSTRAINT platformgaugerollups_default_pkey PRIMARY KEY (sourceid, created);

ALTER TABLE ONLY platformhistorysources
    ADD CONSTRAINT platformhistorysources_pkey PRIMARY KEY (id);

ALTER TABLE ONLY platformhistorysources
    ADD CONSTRAINT platformhistorysources_platformid_nodeid_key UNIQUE (platformid, nodeid);

ALTER TABLE ONLY platformiocoarserollups
    ADD CONSTRAINT platformiocoarserollups_pkey PRIMARY KEY (sourceid, created, containerid);

ALTER TABLE ONLY platformiocoarserollups_default
    ADD CONSTRAINT platformiocoarserollups_default_pkey PRIMARY KEY (sourceid, created, containerid);

ALTER TABLE ONLY platformiorollups
    ADD CONSTRAINT platformiorollups_pkey PRIMARY KEY (sourceid, created, containerid);

ALTER TABLE ONLY platformiorollups_default
    ADD CONSTRAINT platformiorollups_default_pkey PRIMARY KEY (sourceid, created, containerid);

ALTER TABLE ONLY platformnodeiostats
    ADD CONSTRAINT platformnodeiostats_pkey PRIMARY KEY (platformid, nodeid, created);

ALTER TABLE ONLY resourcecopies
    ADD CONSTRAINT resourcecopies_pkey PRIMARY KEY (id);

ALTER TABLE ONLY resourcecopyrestores
    ADD CONSTRAINT resourcecopyrestores_copyid_sourcevolume_key UNIQUE (copyid, sourcevolume);

ALTER TABLE ONLY resourcecopyrestores
    ADD CONSTRAINT resourcecopyrestores_pkey PRIMARY KEY (restoreid);

ALTER TABLE ONLY scriptexecutorreservations
    ADD CONSTRAINT scriptexecutorreservations_pkey PRIMARY KEY (attemptid);

ALTER TABLE ONLY scriptexecutorreservations
    ADD CONSTRAINT scriptexecutorreservations_runid_key UNIQUE (runid);

ALTER TABLE ONLY secretusegrants
    ADD CONSTRAINT secretusegrants_pkey PRIMARY KEY (secretid, scope, resourceid);

ALTER TABLE ONLY stackfileaudit
    ADD CONSTRAINT stackfileaudit_pkey PRIMARY KEY (id);

ALTER TABLE ONLY stackfilerevisions
    ADD CONSTRAINT stackfilerevisions_pkey PRIMARY KEY (stackid, id);

ALTER TABLE ONLY stackfilesets
    ADD CONSTRAINT stackfilesets_pkey PRIMARY KEY (stackid, id);

ALTER TABLE ONLY statisticsowners
    ADD CONSTRAINT statisticsowners_pkey PRIMARY KEY (id);

ALTER TABLE ONLY statisticsowners
    ADD CONSTRAINT statisticsowners_sourceid_kind_deploymentid_stackid_service_key UNIQUE NULLS NOT DISTINCT (sourceid, kind, deploymentid, stackid, servicestackid, swarmserviceid, dockerserviceid, dockertaskid, servicename, replicakey);

ALTER TABLE ONLY statisticsrollups
    ADD CONSTRAINT statisticsrollups_pkey PRIMARY KEY (sourceid, created);

ALTER TABLE ONLY statisticsrollups_default
    ADD CONSTRAINT statisticsrollups_default_pkey PRIMARY KEY (sourceid, created);

ALTER TABLE ONLY statisticssamples
    ADD CONSTRAINT statisticssamples_pkey PRIMARY KEY (sourceid, created);

ALTER TABLE ONLY statisticssamples_default
    ADD CONSTRAINT statisticssamples_default_pkey PRIMARY KEY (sourceid, created);

ALTER TABLE ONLY statisticssources
    ADD CONSTRAINT statisticssources_containerid_key UNIQUE (containerid);

ALTER TABLE ONLY statisticssources
    ADD CONSTRAINT statisticssources_pkey PRIMARY KEY (id);

ALTER TABLE ONLY statisticssources
    ADD CONSTRAINT statisticssources_platformid_dockertaskid_key UNIQUE (platformid, dockertaskid);

ALTER TABLE ONLY updatescheduleruns
    ADD CONSTRAINT updatescheduleruns_minute_key UNIQUE (minute);

ALTER TABLE ONLY updatescheduleruns
    ADD CONSTRAINT updatescheduleruns_pkey PRIMARY KEY (id);

ALTER TABLE ONLY workloadassessments
    ADD CONSTRAINT workloadassessments_deploymentid_key UNIQUE (deploymentid);

ALTER TABLE ONLY workloadassessments
    ADD CONSTRAINT workloadassessments_stackid_key UNIQUE (stackid);

ALTER TABLE ONLY workloadassessments
    ADD CONSTRAINT workloadassessments_swarmserviceid_key UNIQUE (swarmserviceid);

ALTER TABLE ONLY workloadconfigfiles
    ADD CONSTRAINT workloadconfigfiles_pkey PRIMARY KEY (id);

ALTER TABLE ONLY workloadsecuritychecks
    ADD CONSTRAINT workloadsecuritychecks_deploymentid_key UNIQUE (deploymentid);

ALTER TABLE ONLY workloadsecuritychecks
    ADD CONSTRAINT workloadsecuritychecks_pkey PRIMARY KEY (id);

ALTER TABLE ONLY workloadsecuritychecks
    ADD CONSTRAINT workloadsecuritychecks_stackid_key UNIQUE (stackid);

ALTER TABLE ONLY workloadsecuritychecks
    ADD CONSTRAINT workloadsecuritychecks_swarmserviceid_key UNIQUE (swarmserviceid);

ALTER TABLE ONLY workloadsecurityoverrides
    ADD CONSTRAINT workloadsecurityoverrides_deploymentid_key UNIQUE (deploymentid);

ALTER TABLE ONLY workloadsecurityoverrides
    ADD CONSTRAINT workloadsecurityoverrides_pkey PRIMARY KEY (id);

ALTER TABLE ONLY workloadsecurityoverrides
    ADD CONSTRAINT workloadsecurityoverrides_stackid_key UNIQUE (stackid);

ALTER TABLE ONLY workloadsecurityoverrides
    ADD CONSTRAINT workloadsecurityoverrides_swarmserviceid_key UNIQUE (swarmserviceid);

-- Indexes

CREATE INDEX images_update_due ON images USING btree (checkregistrygeneration, nextupdatecheck, id) WHERE ((controlstate = 'Idle'::text) AND (json_array_length(tags) > 0));

CREATE UNIQUE INDEX ix__containers_dockercontainerid_platformid ON containers USING btree (dockercontainerid, platformid) WHERE (dockernodeid IS NULL);

CREATE UNIQUE INDEX ix__containers_dockercontainerid_platformid_dockernodeid ON containers USING btree (dockercontainerid, platformid, dockernodeid) WHERE (dockernodeid IS NOT NULL);

CREATE INDEX ix_activityevents_createdat_id ON activityevents USING btree (createdat DESC, id DESC);

CREATE INDEX ix_activityevents_createdbyactorid ON activityevents USING btree (createdbyactorid);

CREATE INDEX ix_activityevents_eventtype ON activityevents USING btree (eventtype);

CREATE INDEX ix_activityevents_platform_createdat ON activityevents USING btree (platformid, createdat);

CREATE INDEX ix_activityevents_resource_createdat ON activityevents USING btree (resourceid, createdat);

CREATE INDEX ix_activityevents_status ON activityevents USING btree (status);

CREATE INDEX ix_actorroles_actorid ON actorroles USING btree (actorid);

CREATE INDEX ix_actorroles_roleid ON actorroles USING btree (roleid);

CREATE INDEX ix_actorteammemberships_memberactorid ON actorteammemberships USING btree (memberactorid);

CREATE UNIQUE INDEX ix_agentupdateoperations_active ON agentupdateoperations USING btree ((true)) WHERE (NOT finished);

CREATE INDEX ix_alertchannels_createdbyactorid ON alertchannels USING btree (createdbyactorid);

CREATE INDEX ix_alertdeliveryoutbox_alertchannelid ON alertdeliveryoutbox USING btree (alertchannelid);

CREATE INDEX ix_alertdeliveryoutbox_alerteventid ON alertdeliveryoutbox USING btree (alerteventid);

CREATE INDEX ix_alertdeliveryoutbox_due ON alertdeliveryoutbox USING btree (nextattemptat, id) WHERE (status = ANY (ARRAY['Pending'::text, 'Delivering'::text]));

CREATE UNIQUE INDEX ix_alertdeliveryoutbox_event_channel ON alertdeliveryoutbox USING btree (alerteventid, alertchannelid);

CREATE INDEX ix_alertevents_alertruleid ON alertevents USING btree (alertruleid);

CREATE INDEX ix_alertevents_open_unmanagedcontainerid ON alertevents USING btree (unmanagedcontainerid) WHERE ((resolvedat IS NULL) AND (unmanagedcontainerid IS NOT NULL));

CREATE UNIQUE INDEX ix_alertevents_openincidentkey ON alertevents USING btree (openincidentkey);

CREATE INDEX ix_alertevents_resource_createdat ON alertevents USING btree (resourceid, createdat);

CREATE INDEX ix_alertevents_resourcetype ON alertevents USING btree (resourcetype);

CREATE INDEX ix_alertevents_type ON alertevents USING btree (type);

CREATE INDEX ix_alertevents_unresolved_resource ON alertevents USING btree (resourceid) WHERE (resolvedat IS NULL);

CREATE INDEX ix_alertobservations_available ON alertobservations USING btree (availableat, id);

CREATE INDEX ix_alertrulechannels_alertchannelid ON alertrulechannels USING btree (alertchannelid);

CREATE INDEX ix_alertrules_createdbyactorid ON alertrules USING btree (createdbyactorid);

CREATE INDEX ix_alertrules_type ON alertrules USING btree (type);

CREATE INDEX ix_alertrulestates_createdbyactorid ON alertrulestates USING btree (createdbyactorid);

CREATE INDEX ix_backuppolicies_archivedat ON backuppolicies USING btree (archivedat);

CREATE INDEX ix_backuppolicies_backuprepositoryid ON backuppolicies USING btree (backuprepositoryid);

CREATE INDEX ix_backuppolicies_controlstate_controlstartedat ON backuppolicies USING btree (controlstate, controlstartedat);

CREATE INDEX ix_backuppolicies_createdbyactorid ON backuppolicies USING btree (createdbyactorid);

CREATE INDEX ix_backuppolicies_globalsearch_name_trgm ON backuppolicies USING gin (name gin_trgm_ops) WHERE (archivedat IS NULL);

CREATE UNIQUE INDEX ix_backuppolicies_normalizedname ON backuppolicies USING btree (normalizedname);

CREATE INDEX ix_backuppolicies_runasactorid ON backuppolicies USING btree (runasactorid);

CREATE INDEX ix_backuppolicies_schedule ON backuppolicies USING btree (enabled, cron);

CREATE INDEX ix_backuppolicies_source_gin ON backuppolicies USING gin (source);

CREATE INDEX ix_backuprepositories_archivedat ON backuprepositories USING btree (archivedat);

CREATE INDEX ix_backuprepositories_controlstate_controlstartedat ON backuprepositories USING btree (controlstate, controlstartedat);

CREATE INDEX ix_backuprepositories_createdbyactorid ON backuprepositories USING btree (createdbyactorid);

CREATE INDEX ix_backuprepositories_globalsearch_name_trgm ON backuprepositories USING gin (name gin_trgm_ops) WHERE (archivedat IS NULL);

CREATE INDEX ix_backuprepositories_globalsearch_type_trgm ON backuprepositories USING gin (type gin_trgm_ops) WHERE (archivedat IS NULL);

CREATE UNIQUE INDEX ix_backuprepositories_normalizedname ON backuprepositories USING btree (normalizedname);

CREATE INDEX ix_backuprepositories_passwordsecretid ON backuprepositories USING btree (passwordsecretid);

CREATE INDEX ix_backuprepositories_status ON backuprepositories USING btree (status);

CREATE INDEX ix_backuprepositoryleases_expiresat ON backuprepositoryleases USING btree (expiresat);

CREATE INDEX ix_backuprepositoryvalidations_platformid ON backuprepositoryvalidations USING btree (platformid);

CREATE INDEX ix_backuprepositoryvalidations_repository_location_platform ON backuprepositoryvalidations USING btree (backuprepositoryid, location, platformid);

CREATE INDEX ix_backuprestorerunlogs_restorerun_createdat ON backuprestorerunlogs USING btree (backuprestorerunid, createdat);

CREATE INDEX ix_backuprestoreruns_backuprun_queuedat ON backuprestoreruns USING btree (backuprunid, queuedat);

CREATE INDEX ix_backuprestoreruns_nextattempt ON backuprestoreruns USING btree (nextattemptat, queuedat, id) WHERE (status = 'Queued'::text);

CREATE INDEX ix_backuprestoreruns_queuedat ON backuprestoreruns USING btree (queuedat);

CREATE INDEX ix_backuprestoreruns_repository_status ON backuprestoreruns USING btree (backuprepositoryid, status);

CREATE INDEX ix_backuprestoreruns_sourcerunitem ON backuprestoreruns USING btree (sourcebackuprunitemid);

CREATE INDEX ix_backuprestoreruns_status_queuedat ON backuprestoreruns USING btree (status, queuedat);

CREATE INDEX ix_backuprestoreruns_targetvolume ON backuprestoreruns USING btree (targetplatformid, targetdockernodeid, targetvolumename);

CREATE INDEX ix_backuprestoreruns_triggeredbyactorid ON backuprestoreruns USING btree (triggeredbyactorid);

CREATE INDEX ix_backuprunitems_platform_volume ON backuprunitems USING btree (platformid, dockernodeid, volumename);

CREATE INDEX ix_backuprunitems_resticsnapshotid ON backuprunitems USING btree (resticsnapshotid);

CREATE UNIQUE INDEX ix_backuprunitems_run_standalonebind ON backuprunitems USING btree (backuprunid, platformid, hostpath) WHERE ((dockernodeid IS NULL) AND (hostpath IS NOT NULL));

CREATE UNIQUE INDEX ix_backuprunitems_run_standalonevolume ON backuprunitems USING btree (backuprunid, platformid, volumename) WHERE ((dockernodeid IS NULL) AND (hostpath IS NULL));

CREATE INDEX ix_backuprunitems_run_status ON backuprunitems USING btree (backuprunid, status);

CREATE UNIQUE INDEX ix_backuprunitems_run_swarmbind ON backuprunitems USING btree (backuprunid, platformid, dockernodeid, hostpath) WHERE ((dockernodeid IS NOT NULL) AND (hostpath IS NOT NULL));

CREATE UNIQUE INDEX ix_backuprunitems_run_swarmvolume ON backuprunitems USING btree (backuprunid, platformid, dockernodeid, volumename) WHERE ((dockernodeid IS NOT NULL) AND (hostpath IS NULL));

CREATE INDEX ix_backuprunlogs_run_createdat ON backuprunlogs USING btree (backuprunid, createdat);

CREATE UNIQUE INDEX ix_backupruns_active_policy ON backupruns USING btree (backuppolicyid) WHERE (status = ANY (ARRAY['Queued'::text, 'Preparing'::text, 'Running'::text, 'ApplyingRetention'::text]));

CREATE INDEX ix_backupruns_dispatch ON backupruns USING btree (nextattemptat, queuedat, id) WHERE (status = 'Queued'::text);

CREATE INDEX ix_backupruns_latest_scheduled ON backupruns USING btree (backuppolicyid, queuedat DESC, id DESC) WHERE (trigger = 'Schedule'::text);

CREATE INDEX ix_backupruns_policy_completed ON backupruns USING btree (backuppolicyid, completedat DESC, id DESC) INCLUDE (status) WHERE ((completedat IS NOT NULL) AND (status <> 'Cancelled'::text));

CREATE INDEX ix_backupruns_policy_queuedat ON backupruns USING btree (backuppolicyid, queuedat DESC, id DESC) INCLUDE (status);

CREATE INDEX ix_backupruns_queuedat ON backupruns USING btree (queuedat);

CREATE INDEX ix_backupruns_repository_status ON backupruns USING btree (backuprepositoryid, status);

CREATE INDEX ix_backupruns_snapshotavailability ON backupruns USING btree (snapshotavailability);

CREATE INDEX ix_backupruns_status_queuedat ON backupruns USING btree (status, queuedat);

CREATE INDEX ix_backupruns_triggeredbyactorid ON backupruns USING btree (triggeredbyactorid);

CREATE INDEX ix_backupsourceleases_expiresat ON backupsourceleases USING btree (expiresat);

CREATE INDEX ix_buildagentpools_archivedat ON buildagentpools USING btree (archivedat);

CREATE INDEX ix_buildagentpools_controltriggeredby ON buildagentpools USING btree (controltriggeredby);

CREATE INDEX ix_buildagentpools_createdbyactorid ON buildagentpools USING btree (createdbyactorid);

CREATE INDEX ix_buildagentpools_enabled ON buildagentpools USING btree (enabled);

CREATE INDEX ix_buildagentpools_globalsearch_name_trgm ON buildagentpools USING gin (name gin_trgm_ops) WHERE (archivedat IS NULL);

CREATE INDEX ix_buildagentpools_globalsearch_provider_trgm ON buildagentpools USING gin (provider gin_trgm_ops) WHERE (archivedat IS NULL);

CREATE UNIQUE INDEX ix_buildagentpools_normalizedname ON buildagentpools USING btree (normalizedname);

CREATE INDEX ix_buildagentpools_provider ON buildagentpools USING btree (provider);

CREATE UNIQUE INDEX ix_buildcompletionqueue_active ON buildcompletionqueue USING btree (resourceid, resourcetype) WHERE (status = 'Processing'::text);

CREATE UNIQUE INDEX ix_buildcompletionqueue_pending ON buildcompletionqueue USING btree (resourceid, resourcetype, buildprojectid) WHERE (status = 'Queued'::text);

CREATE INDEX ix_buildcompletionqueue_ready ON buildcompletionqueue USING btree (status, queuedat, id);

CREATE INDEX ix_buildexecutorcleanupreceipts_run ON buildexecutorcleanupreceipts USING btree (runid);

CREATE INDEX ix_buildexecutorreservations_daemon ON buildexecutorreservations USING btree (daemonid);

CREATE INDEX ix_buildprojects_archivedat ON buildprojects USING btree (archivedat);

CREATE INDEX ix_buildprojects_buildagentpoolid ON buildprojects USING btree (buildagentpoolid);

CREATE INDEX ix_buildprojects_builderkind ON buildprojects USING btree (builderkind);

CREATE INDEX ix_buildprojects_controlstate_controlstartedat ON buildprojects USING btree (controlstate, controlstartedat);

CREATE INDEX ix_buildprojects_createdbyactorid ON buildprojects USING btree (createdbyactorid);

CREATE INDEX ix_buildprojects_gitrepositoryid ON buildprojects USING btree (gitrepositoryid);

CREATE INDEX ix_buildprojects_globalsearch_branch_trgm ON buildprojects USING gin (branch gin_trgm_ops) WHERE (archivedat IS NULL);

CREATE INDEX ix_buildprojects_globalsearch_name_trgm ON buildprojects USING gin (name gin_trgm_ops) WHERE (archivedat IS NULL);

CREATE UNIQUE INDEX ix_buildprojects_normalizedname ON buildprojects USING btree (normalizedname);

CREATE INDEX ix_buildprojects_platformid ON buildprojects USING btree (platformid);

CREATE INDEX ix_buildprojects_registryid ON buildprojects USING btree (registryid);

CREATE INDEX ix_buildrunlogs_run_createdat ON buildrunlogs USING btree (buildrunid, createdat);

CREATE UNIQUE INDEX ix_buildruns_active_project ON buildruns USING btree (buildprojectid) WHERE (status = ANY (ARRAY['Queued'::text, 'Preparing'::text, 'Running'::text]));

CREATE INDEX ix_buildruns_gitrepositoryid ON buildruns USING btree (gitrepositoryid);

CREATE INDEX ix_buildruns_project_queuedat ON buildruns USING btree (buildprojectid, queuedat DESC, id DESC) INCLUDE (status);

CREATE INDEX ix_buildruns_queuedat ON buildruns USING btree (queuedat);

CREATE INDEX ix_buildruns_retention ON buildruns USING btree (completedat, id) WHERE (status = ANY (ARRAY['Succeeded'::text, 'Failed'::text, 'TimedOut'::text, 'Cancelled'::text, 'Interrupted'::text]));

CREATE INDEX ix_buildruns_status_queuedat ON buildruns USING btree (status, queuedat);

CREATE INDEX ix_buildruns_triggeredbyactorid ON buildruns USING btree (triggeredbyactorid);

CREATE INDEX ix_buildspecassignments_reference ON buildspecassignments USING btree (referenceid);

CREATE UNIQUE INDEX ix_citadelinstanceidentity_instanceid ON citadelinstanceidentity USING btree (instanceid);

CREATE INDEX ix_containerhealthhistorycounters_lastid ON containerhealthhistorycounters USING btree (lastid);

CREATE INDEX ix_containerhealthtransitions_change_ordinal ON containerhealthtransitions USING btree (containerid, retentionordinal) WHERE (origin <> 'Sample'::text);

CREATE INDEX ix_containerhealthtransitions_container ON containerhealthtransitions USING btree (containerid, id DESC);

CREATE INDEX ix_containerhealthtransitions_retention ON containerhealthtransitions USING btree (recordedat);

CREATE INDEX ix_containerhealthtransitions_sample_ordinal ON containerhealthtransitions USING btree (containerid, retentionordinal) WHERE (origin = 'Sample'::text);

CREATE INDEX ix_containerpolicyfindings_platform ON containerpolicyfindings USING btree (platformid);

CREATE INDEX ix_containers_containeroperationid ON containers USING btree (containeroperationid, controlstartedat) WHERE (containeroperationid IS NOT NULL);

CREATE INDEX ix_containers_controltriggeredby ON containers USING btree (controltriggeredby);

CREATE INDEX ix_containers_deploymentid ON containers USING btree (deploymentid);

CREATE INDEX ix_containers_dockerimageid ON containers USING btree (dockerimageid);

CREATE INDEX ix_containers_imageid ON containers USING btree (imageid);

CREATE INDEX ix_containers_platformid ON containers USING btree (platformid);

CREATE INDEX ix_containers_platformid_dockernodeid ON containers USING btree (platformid, dockernodeid);

CREATE INDEX ix_containers_stackid ON containers USING btree (stackid);

CREATE INDEX ix_dashboards_picker ON dashboards USING btree (lower(name), id);

CREATE INDEX ix_dashboards_private_owner ON dashboards USING btree (owneractorid) WHERE (visibility = 'Private'::text);

CREATE UNIQUE INDEX ix_dashboards_unique_name ON dashboards USING btree (lower(name));

CREATE INDEX ix_dataexecutorreservations_daemon ON dataexecutorreservations USING btree (daemonid);

CREATE INDEX ix_dataexecutorreservations_owner ON dataexecutorreservations USING btree (ownerid, attemptid);

CREATE INDEX ix_deployments_containeroperationid ON deployments USING btree (containeroperationid, controlstartedat) WHERE (containeroperationid IS NOT NULL);

CREATE INDEX ix_deployments_controltriggeredby ON deployments USING btree (controltriggeredby);

CREATE INDEX ix_deployments_createdbyactorid ON deployments USING btree (createdbyactorid);

CREATE INDEX ix_deployments_globalsearch_name_trgm ON deployments USING gin (name gin_trgm_ops);

CREATE UNIQUE INDEX ix_deployments_name_platformid ON deployments USING btree (name, platformid);

CREATE INDEX ix_deployments_platformid ON deployments USING btree (platformid);

CREATE INDEX ix_deployments_updatecheckid ON deployments USING btree (controlstartedat, id) WHERE (updatecheckid IS NOT NULL);

CREATE UNIQUE INDEX ix_edgeagentbindings_activeagentfingerprint ON edgeagentbindings USING btree (agentfingerprint) WHERE (revokedatutc IS NULL);

CREATE UNIQUE INDEX ix_edgeagentbindings_activeagentid ON edgeagentbindings USING btree (agentid) WHERE (revokedatutc IS NULL);

CREATE UNIQUE INDEX ix_edgeagentbindings_activedaemon ON edgeagentbindings USING btree (resourcetype, dockerdaemonid) WHERE ((dockerdaemonid IS NOT NULL) AND (revokedatutc IS NULL));

CREATE UNIQUE INDEX ix_edgeagentbindings_activenode ON edgeagentbindings USING btree (resourcetype, resourceid, dockernodeid) WHERE ((dockernodeid IS NOT NULL) AND (revokedatutc IS NULL));

CREATE UNIQUE INDEX ix_edgeagentbindings_activeresource ON edgeagentbindings USING btree (resourcetype, resourceid) WHERE ((dockernodeid IS NULL) AND (revokedatutc IS NULL));

CREATE INDEX ix_edgeagentenrollments_createdbyactorid ON edgeagentenrollments USING btree (createdbyactorid);

CREATE INDEX ix_edgeagentenrollments_platformid_expiresatutc ON edgeagentenrollments USING btree (platformid, expiresatutc);

CREATE INDEX ix_edgeagentenrollments_resource_expiresatutc ON edgeagentenrollments USING btree (resourcetype, resourceid, expiresatutc);

CREATE UNIQUE INDEX ix_edgeagentenrollments_tokenhash ON edgeagentenrollments USING btree (tokenhash);

CREATE INDEX ix_credentials_createdbyactorid ON credentials USING btree (createdbyactorid);

CREATE UNIQUE INDEX ix_credentials_name ON credentials USING btree (name);

CREATE INDEX ix_gitrepositories_controltriggeredby ON gitrepositories USING btree (controltriggeredby);

CREATE INDEX ix_gitrepositories_createdbyactorid ON gitrepositories USING btree (createdbyactorid);

CREATE INDEX ix_gitrepositories_credentialid ON gitrepositories USING btree (credentialid);

CREATE INDEX ix_gitrepositories_globalsearch_name_trgm ON gitrepositories USING gin (name gin_trgm_ops);

CREATE INDEX ix_gitrepositories_globalsearch_url_trgm ON gitrepositories USING gin (url gin_trgm_ops);

CREATE UNIQUE INDEX ix_gitrepositories_name ON gitrepositories USING btree (name);

CREATE UNIQUE INDEX ix_gitrepositoryrefs_gitrepositoryid_branch ON gitrepositoryrefs USING btree (gitrepositoryid, branch);

CREATE INDEX ix_hostupdatealertstates_due ON hostupdatealertstates USING btree (dueat, id);

CREATE INDEX ix_images_controltriggeredby ON images USING btree (controltriggeredby);

CREATE UNIQUE INDEX ix_images_dockerimageid_platformid ON images USING btree (dockerimageid, platformid);

CREATE INDEX ix_images_platformid ON images USING btree (platformid);

CREATE INDEX ix_images_registryid ON images USING btree (registryid);

CREATE INDEX ix_installedlicenses_installedbyactorid ON installedlicenses USING btree (installedbyactorid);

CREATE INDEX ix_instancesetupstates_initialadministratoractorid ON instancesetupstates USING btree (initialadministratoractorid);

CREATE UNIQUE INDEX ix_instanceupdates_owner ON instanceupdates USING btree (instanceid) WHERE ownsinstallation;

CREATE INDEX ix_mfachallenges_expiresat ON mfachallenges USING btree (expiresat);

CREATE INDEX ix_mfachallenges_userid ON mfachallenges USING btree (userid);

CREATE INDEX ix_mfasetupsessions_expiresat ON mfasetupsessions USING btree (expiresat);

CREATE INDEX ix_mfasetupsessions_userid ON mfasetupsessions USING btree (userid);

CREATE UNIQUE INDEX ix_oidcexternallogins_providerid_subject ON oidcexternallogins USING btree (providerid, subject);

CREATE INDEX ix_oidcexternallogins_userid ON oidcexternallogins USING btree (userid);

CREATE INDEX ix_oidcloginstates_expiresat ON oidcloginstates USING btree (expiresat);

CREATE INDEX ix_oidcloginstates_providerid ON oidcloginstates USING btree (providerid);

CREATE UNIQUE INDEX ix_oidcloginstates_statehash ON oidcloginstates USING btree (statehash);

CREATE INDEX ix_oidcproviders_createdbyactorid ON oidcproviders USING btree (createdbyactorid);

CREATE INDEX ix_oidcproviders_defaultroleid ON oidcproviders USING btree (defaultroleid);

CREATE INDEX ix_oidcproviders_enabled ON oidcproviders USING btree (enabled);

CREATE UNIQUE INDEX ix_oidcproviders_name ON oidcproviders USING btree (name);

CREATE INDEX ix_permissions_roleid ON permissions USING btree (roleid);

CREATE UNIQUE INDEX ix_permissions_roleid_resourcetype ON permissions USING btree (roleid, resourcetype);

CREATE INDEX ix_platformgaugerollups_created ON ONLY platformgaugerollups USING btree (created);

CREATE INDEX ix_platformiocoarserollups_created ON ONLY platformiocoarserollups USING btree (created);

CREATE INDEX ix_platformiorollups_created ON ONLY platformiorollups USING btree (created);

CREATE INDEX ix_platformnodeiostats_created ON platformnodeiostats USING btree (created);

CREATE INDEX ix_platformnodeiostats_platform_created ON platformnodeiostats USING btree (platformid, created);

CREATE UNIQUE INDEX ix_platforms_address ON platforms USING btree (address);

CREATE UNIQUE INDEX ix_platforms_clusterid ON platforms USING btree (clusterid) WHERE (clusterid IS NOT NULL);

CREATE INDEX ix_platforms_globalsearch_address_trgm ON platforms USING gin (address gin_trgm_ops);

CREATE INDEX ix_platforms_globalsearch_name_trgm ON platforms USING gin (name gin_trgm_ops);

CREATE INDEX ix_platformstats_alertpending ON platformstats USING btree (created, id) WHERE alertpending;

CREATE INDEX ix_platformstats_created ON platformstats USING btree (created);

CREATE UNIQUE INDEX ix_platformstats_platformid_created ON platformstats USING btree (platformid, created);

CREATE INDEX ix_refreshtokens_expiresat ON refreshtokens USING btree (expiresat);

CREATE INDEX ix_refreshtokens_userid ON refreshtokens USING btree (userid);

CREATE INDEX ix_registries_createdbyactorid ON registries USING btree (createdbyactorid);

CREATE INDEX ix_registries_globalsearch_name_trgm ON registries USING gin (name gin_trgm_ops);

CREATE INDEX ix_registries_globalsearch_registryhost_trgm ON registries USING gin (registryhost gin_trgm_ops);

CREATE UNIQUE INDEX ix_registries_name ON registries USING btree (name);

CREATE INDEX ix_resourceaccesses_actor_resourcetype ON resourceaccesses USING btree (actorid, resourcetype);

CREATE INDEX ix_resourceaccesses_permissionlookup ON resourceaccesses USING btree (resourcetype, resourceid, actorid, permissionlevel);

CREATE UNIQUE INDEX ix_resourceaccesses_resourcetype_resourceid_actorid ON resourceaccesses USING btree (resourcetype, resourceid, actorid);

CREATE INDEX ix_resourcebindings_global_lower_name ON resourcebindings USING btree (lower(name)) WHERE ((scope = 'Global'::text) AND (resourceid IS NULL));

CREATE UNIQUE INDEX ix_resourcebindings_scope_name_global ON resourcebindings USING btree (scope, name) WHERE (resourceid IS NULL);

CREATE UNIQUE INDEX ix_resourcebindings_scope_resourceid_name ON resourcebindings USING btree (scope, resourceid, name) WHERE (resourceid IS NOT NULL);

CREATE INDEX ix_resourcebindings_secretid ON resourcebindings USING btree (secretid);

CREATE INDEX ix_resourcecopies_pending ON resourcecopies USING btree (updatedat, id) WHERE (status = ANY (ARRAY['Restoring'::text, 'Cancelling'::text, 'Cleaning'::text]));

CREATE INDEX ix_resourcecopies_review_expiry ON resourcecopies USING btree (createdat) WHERE (status = 'Review'::text);

CREATE INDEX ix_resourcetags_createdbyactorid ON resourcetags USING btree (createdbyactorid);

CREATE INDEX ix_resourcetags_filter ON resourcetags USING btree (resourcetype, tagid, resourceid);

CREATE INDEX ix_resourcetags_resource ON resourcetags USING btree (resourcetype, resourceid);

CREATE INDEX ix_resourcetags_tagid ON resourcetags USING btree (tagid);

CREATE INDEX ix_scriptexecutorreservations_daemon ON scriptexecutorreservations USING btree (daemonid);

CREATE UNIQUE INDEX ix_scriptruns_active_action ON scriptruns USING btree (scriptid) WHERE (status = ANY (ARRAY['Queued'::text, 'Running'::text]));

CREATE INDEX ix_scriptruns_latest_scheduled ON scriptruns USING btree (scriptid, queuedat DESC, id DESC) WHERE (trigger = 'Schedule'::text);

CREATE INDEX ix_scriptruns_retention ON scriptruns USING btree (finishedat) WHERE (status <> ALL (ARRAY['Queued'::text, 'Running'::text]));

CREATE INDEX ix_scriptruns_runasactorid ON scriptruns USING btree (runasactorid);

CREATE INDEX ix_scriptruns_scriptid_queuedat ON scriptruns USING btree (scriptid, queuedat DESC, id DESC) INCLUDE (status);

CREATE INDEX ix_scriptruns_status_queuedat ON scriptruns USING btree (status, queuedat);

CREATE INDEX ix_scriptruns_triggeredbyactorid ON scriptruns USING btree (triggeredbyactorid);

CREATE INDEX ix_scripts_controlstate_controlstartedat ON scripts USING btree (controlstate, controlstartedat);

CREATE INDEX ix_scripts_createdbyactorid ON scripts USING btree (createdbyactorid);

CREATE INDEX ix_scripts_globalsearch_name_trgm ON scripts USING gin (name gin_trgm_ops);

CREATE UNIQUE INDEX ix_scripts_name ON scripts USING btree (name);

CREATE INDEX ix_scripts_runasactorid ON scripts USING btree (runasactorid);

CREATE INDEX ix_scripts_schedule ON scripts USING btree (enabled, scheduleenabled, schedulecron);

CREATE INDEX ix_secretdefinitions_name ON secretdefinitions USING btree (name);

CREATE INDEX ix_secretdefinitions_providerid ON secretdefinitions USING btree (providerid);

CREATE UNIQUE INDEX ix_secretproviders_name ON secretproviders USING btree (name);

CREATE UNIQUE INDEX ix_serviceaccounts_activename ON serviceaccounts USING btree (name) WHERE (archivedatutc IS NULL);

CREATE UNIQUE INDEX ix_serviceaccounts_actorid ON serviceaccounts USING btree (actorid);

CREATE INDEX ix_serviceaccounttokens_account_createdat ON serviceaccounttokens USING btree (serviceaccountid, createdatutc DESC);

CREATE UNIQUE INDEX ix_serviceaccounttokens_accountname ON serviceaccounttokens USING btree (serviceaccountid, name);

CREATE INDEX ix_serviceaccounttokens_activelookup ON serviceaccounttokens USING btree (serviceaccountid, revokedatutc, expiresatutc);

CREATE INDEX ix_stack_project_reservations_stack ON stackswarmnamespacereservations USING btree (stackid);

CREATE INDEX ix_stackreleases_createdbyactorid ON stackreleases USING btree (createdbyactorid);

CREATE INDEX ix_stackreleases_git_dependency ON stackreleases USING hash ((((translate(lower((spec ->> 'GitRepoId'::text)), '{}-'::text, ''::text) || ':'::text) || (spec ->> 'Branch'::text)))) WHERE (spec ? 'GitRepoId'::text);

CREATE INDEX ix_stackreleases_platformid ON stackreleases USING btree (platformid);

CREATE INDEX ix_stackreleases_stackid ON stackreleases USING btree (stackid);

CREATE INDEX ix_stackreleaseswarmresources_platform_kind_name ON stackreleaseswarmresources USING btree (platformid, kind, dockerresourcename);

CREATE UNIQUE INDEX ix_stackreleaseswarmresources_release_kind_resourceid ON stackreleaseswarmresources USING btree (stackreleaseid, kind, dockerresourceid);

CREATE INDEX ix_stackreleasevolumebindings_platform_volumename ON stackreleasevolumebindings USING btree (platformid, volumename);

CREATE UNIQUE INDEX ix_stackreleasevolumebindings_release_volumename ON stackreleasevolumebindings USING btree (stackreleaseid, volumename);

CREATE INDEX ix_stacks_containeroperationid ON stacks USING btree (containeroperationid, controlstartedat) WHERE (containeroperationid IS NOT NULL);

CREATE INDEX ix_stacks_controltriggeredby ON stacks USING btree (controltriggeredby);

CREATE INDEX ix_stacks_createdbyactorid ON stacks USING btree (createdbyactorid);

CREATE INDEX ix_stacks_currentstackreleaseid ON stacks USING btree (currentstackreleaseid);

CREATE INDEX ix_stacks_globalsearch_name_trgm ON stacks USING gin (name gin_trgm_ops);

CREATE INDEX ix_stackwebhookdeployqueue_gitrepositoryid ON stackwebhookdeployqueue USING btree (gitrepositoryid);

CREATE INDEX ix_stackwebhookdeployqueue_ready ON stackwebhookdeployqueue USING btree (status, availableat, queuedat);

CREATE INDEX ix_stackwebhookdeployqueue_stackid ON stackwebhookdeployqueue USING btree (stackid);

CREATE INDEX ix_statisticsowners_deployment ON statisticsowners USING btree (deploymentid) WHERE (deploymentid IS NOT NULL);

CREATE INDEX ix_statisticsowners_service ON statisticsowners USING btree (swarmserviceid) WHERE (swarmserviceid IS NOT NULL);

CREATE INDEX ix_statisticsowners_servicestack ON statisticsowners USING btree (servicestackid, servicename) WHERE (servicestackid IS NOT NULL);

CREATE INDEX ix_statisticsowners_stack ON statisticsowners USING btree (stackid, servicename) WHERE (stackid IS NOT NULL);

CREATE INDEX ix_statisticsrollups_created ON ONLY statisticsrollups USING btree (created);

CREATE INDEX ix_statisticsrollups_owner_created ON ONLY statisticsrollups USING btree (ownerid, created) WHERE (ownerid IS NOT NULL);

CREATE INDEX ix_statisticssamples_created ON ONLY statisticssamples USING btree (created);

CREATE INDEX ix_statisticssamples_owner_created ON ONLY statisticssamples USING btree (ownerid, created) WHERE (ownerid IS NOT NULL);

CREATE INDEX ix_statisticssources_platform ON statisticssources USING btree (platformid);

CREATE INDEX ix_swarmnodeagentbootstraps_createdbyactorid ON swarmnodeagentbootstraps USING btree (createdbyactorid);

CREATE UNIQUE INDEX ix_swarmnodeagentbootstraps_dockersecretid ON swarmnodeagentbootstraps USING btree (dockersecretid) WHERE (dockersecretid IS NOT NULL);

CREATE UNIQUE INDEX ix_swarmnodeagentbootstraps_platformversion ON swarmnodeagentbootstraps USING btree (platformid, version);

CREATE UNIQUE INDEX ix_swarmnodeagentbootstraps_tokenhash ON swarmnodeagentbootstraps USING btree (tokenhash);

CREATE UNIQUE INDEX ix_swarmnodeagentinstallations_dockerserviceid ON swarmnodeagentinstallations USING btree (dockerserviceid) WHERE (dockerserviceid IS NOT NULL);

CREATE INDEX ix_swarmnodeagentinstallations_operationactorid ON swarmnodeagentinstallations USING btree (operationactorid);

CREATE INDEX ix_swarmnodeimageprojections_contentidentity ON swarmnodeimageprojections USING btree (platformid, contentidentity);

CREATE UNIQUE INDEX ix_swarmnodeimageprojections_runtimeidentity ON swarmnodeimageprojections USING btree (platformid, dockernodeid, dockerimageid);

CREATE INDEX ix_swarmserviceprojections_stackid ON swarmserviceprojections USING btree (stackid);

CREATE INDEX ix_swarmserviceprojections_swarmserviceid ON swarmserviceprojections USING btree (swarmserviceid);

CREATE INDEX ix_swarmservices_controltriggeredby ON swarmservices USING btree (controltriggeredby);

CREATE INDEX ix_swarmservices_createdbyactorid ON swarmservices USING btree (createdbyactorid);

CREATE UNIQUE INDEX ix_swarmservices_dockername_platformid ON swarmservices USING btree (dockername, platformid);

CREATE INDEX ix_swarmservices_globalsearch_name_trgm ON swarmservices USING gin (name gin_trgm_ops);

CREATE UNIQUE INDEX ix_swarmservices_name_platformid ON swarmservices USING btree (name, platformid);

CREATE UNIQUE INDEX ix_swarmservices_platformid_dockerserviceid ON swarmservices USING btree (platformid, dockerserviceid) WHERE (dockerserviceid IS NOT NULL);

CREATE INDEX ix_swarmservices_recoverableoperation ON swarmservices USING btree (operationstate, preparedat);

CREATE INDEX ix_swarmtasks_running_service ON swarmtaskprojections USING btree (platformid, dockerserviceid) WHERE ((NOT isstale) AND (lower(state) = 'running'::text) AND (lower(desiredstate) = 'running'::text));

CREATE INDEX ix_tags_createdbyactorid ON tags USING btree (createdbyactorid);

CREATE UNIQUE INDEX ix_tags_normalizedname ON tags USING btree (normalizedname);

CREATE UNIQUE INDEX ix_teams_actorid ON teams USING btree (actorid);

CREATE UNIQUE INDEX ix_updatescheduleruns_active ON updatescheduleruns USING btree ((true)) WHERE (NOT finished);

CREATE INDEX ix_usermfarecoverycodes_userid ON usermfarecoverycodes USING btree (userid);

CREATE UNIQUE INDEX ix_usermfarecoverycodes_userid_codehash ON usermfarecoverycodes USING btree (userid, codehash);

CREATE UNIQUE INDEX ix_users_actorid ON users USING btree (actorid);

CREATE INDEX ix_users_createdbyactorid ON users USING btree (createdbyactorid);

CREATE UNIQUE INDEX ix_users_email ON users USING btree (email);

CREATE INDEX ix_workloadassessments_platform ON workloadassessments USING btree (platformid);

CREATE INDEX ix_workloadsecuritychecks_due ON workloadsecuritychecks USING btree (platformid, dueat, id);

CREATE INDEX ix_workloadsecurityoverrides_platform ON workloadsecurityoverrides USING btree (platformid);

CREATE INDEX jobdiagnosticbuckets_bucket ON jobdiagnosticbuckets USING btree (bucket);

CREATE INDEX jobdiagnosticbuckets_pending ON jobdiagnosticbuckets USING btree (bucket) WHERE (resolutionms = 300000);

CREATE INDEX jobdiagnosticevents_job ON jobdiagnosticevents USING btree (jobid, observed DESC);

CREATE INDEX jobdiagnosticevents_observed ON jobdiagnosticevents USING btree (observed DESC);

CREATE INDEX jobdiagnosticsessions_heartbeat ON jobdiagnosticsessions USING btree (heartbeat DESC);

CREATE INDEX platformgaugerollups_default_created_idx ON platformgaugerollups_default USING btree (created);

CREATE INDEX platformiocoarserollups_default_created_idx ON platformiocoarserollups_default USING btree (created);

CREATE INDEX platformiorollups_default_created_idx ON platformiorollups_default USING btree (created);

CREATE INDEX statisticsrollups_default_created_idx ON statisticsrollups_default USING btree (created);

CREATE INDEX statisticsrollups_default_ownerid_created_idx ON statisticsrollups_default USING btree (ownerid, created) WHERE (ownerid IS NOT NULL);

CREATE INDEX statisticssamples_default_created_idx ON statisticssamples_default USING btree (created);

CREATE INDEX statisticssamples_default_ownerid_created_idx ON statisticssamples_default USING btree (ownerid, created) WHERE (ownerid IS NOT NULL);

CREATE UNIQUE INDEX ux_activityevents_policy_evaluation ON activityevents USING btree (resourceid, eventtype, (((info)::jsonb ->> 'operation_id'::text))) WHERE (eventtype = ANY (ARRAY['DeploymentPolicyEvaluated'::text, 'StackPolicyEvaluated'::text]));

CREATE UNIQUE INDEX ux_resourcecopies_name ON resourcecopies USING btree (kind, lower(name)) WHERE (status = ANY (ARRAY['Restoring'::text, 'Cancelling'::text]));

CREATE INDEX workloadconfigfiles_deployment ON workloadconfigfiles USING btree (deploymentid);

CREATE INDEX workloadconfigfiles_service ON workloadconfigfiles USING btree (swarmserviceid);

-- Index attachments

ALTER INDEX ix_platformgaugerollups_created ATTACH PARTITION platformgaugerollups_default_created_idx;

ALTER INDEX platformgaugerollups_pkey ATTACH PARTITION platformgaugerollups_default_pkey;

ALTER INDEX ix_platformiocoarserollups_created ATTACH PARTITION platformiocoarserollups_default_created_idx;

ALTER INDEX platformiocoarserollups_pkey ATTACH PARTITION platformiocoarserollups_default_pkey;

ALTER INDEX ix_platformiorollups_created ATTACH PARTITION platformiorollups_default_created_idx;

ALTER INDEX platformiorollups_pkey ATTACH PARTITION platformiorollups_default_pkey;

ALTER INDEX ix_statisticsrollups_created ATTACH PARTITION statisticsrollups_default_created_idx;

ALTER INDEX ix_statisticsrollups_owner_created ATTACH PARTITION statisticsrollups_default_ownerid_created_idx;

ALTER INDEX statisticsrollups_pkey ATTACH PARTITION statisticsrollups_default_pkey;

ALTER INDEX ix_statisticssamples_created ATTACH PARTITION statisticssamples_default_created_idx;

ALTER INDEX ix_statisticssamples_owner_created ATTACH PARTITION statisticssamples_default_ownerid_created_idx;

ALTER INDEX statisticssamples_pkey ATTACH PARTITION statisticssamples_default_pkey;

-- Triggers

CREATE TRIGGER container_health_execution BEFORE UPDATE OF state ON containers FOR EACH ROW EXECUTE FUNCTION invalidate_container_health_on_state_change();

CREATE TRIGGER container_health_history_number BEFORE INSERT ON containerhealthtransitions FOR EACH ROW EXECUTE FUNCTION number_container_health_history();

CREATE TRIGGER container_health_transition AFTER INSERT OR UPDATE OF state, health ON containers FOR EACH ROW EXECUTE FUNCTION record_container_health_transition();

CREATE TRIGGER dashboard_activity_changed AFTER INSERT OR DELETE OR UPDATE ON activityevents FOR EACH STATEMENT EXECUTE FUNCTION notify_dashboard_activity();

CREATE TRIGGER dashboard_definition_changed AFTER INSERT OR DELETE OR UPDATE ON dashboards FOR EACH ROW EXECUTE FUNCTION notify_dashboard_definition();

CREATE TRIGGER deployment_build_references AFTER INSERT OR DELETE OR UPDATE OF spec, id ON deployments FOR EACH ROW EXECUTE FUNCTION record_build_spec_ids();

CREATE TRIGGER deployment_security_changed AFTER UPDATE ON deployments FOR EACH ROW WHEN ((((old.platformid IS DISTINCT FROM new.platformid) OR (old.controlstate IS DISTINCT FROM new.controlstate)) OR (old.status IS DISTINCT FROM new.status))) EXECUTE FUNCTION dirty_workload_security_check();

CREATE TRIGGER deployment_security_created AFTER INSERT ON deployments FOR EACH ROW EXECUTE FUNCTION dirty_workload_security_check();

CREATE TRIGGER edge_session_security_changed AFTER UPDATE ON edgeagentbindings FOR EACH ROW WHEN ((((old.lastconnectedatutc IS DISTINCT FROM new.lastconnectedatutc) OR (old.revokedatutc IS DISTINCT FROM new.revokedatutc)) OR (old.connectionstatus IS DISTINCT FROM new.connectionstatus))) EXECUTE FUNCTION dirty_platform_security_checks();

CREATE TRIGGER git_ref_stack_check_inputs BEFORE UPDATE OF resolvedcommitsha, status, lasterror, branch, gitrepositoryid ON gitrepositoryrefs FOR EACH ROW WHEN (((lower(old.resolvedcommitsha) IS DISTINCT FROM lower(new.resolvedcommitsha)) OR ((old.status IS DISTINCT FROM new.status) AND (new.status = 'Degraded'::text)) OR ((new.lasterror IS NOT NULL) AND (new.lasterror IS DISTINCT FROM old.lasterror)) OR ((old.branch IS DISTINCT FROM new.branch) OR (old.gitrepositoryid IS DISTINCT FROM new.gitrepositoryid)))) EXECUTE FUNCTION advance_stack_git_check_revision();

CREATE TRIGGER image_check_identity BEFORE UPDATE OF tags, registryid, platformid, dockerimageid ON images FOR EACH ROW WHEN ((((old.tags)::jsonb IS DISTINCT FROM (new.tags)::jsonb) OR (old.registryid IS DISTINCT FROM new.registryid) OR (old.platformid <> new.platformid) OR (old.dockerimageid <> new.dockerimageid))) EXECUTE FUNCTION invalidate_image_update_schedule();

CREATE TRIGGER image_registry_membership AFTER INSERT OR DELETE ON registries FOR EACH ROW EXECUTE FUNCTION advance_image_registry_generation();

CREATE TRIGGER image_registry_revision AFTER UPDATE ON registries FOR EACH ROW WHEN (((old.credentialid IS DISTINCT FROM new.credentialid OR old.registryhost IS DISTINCT FROM new.registryhost) OR ((old.configuration)::jsonb IS DISTINCT FROM (new.configuration)::jsonb) OR ((old.status = 'Disabled'::text) IS DISTINCT FROM (new.status = 'Disabled'::text)))) EXECUTE FUNCTION advance_image_registry_generation();

CREATE CONSTRAINT TRIGGER member_security_changed AFTER UPDATE ON containers DEFERRABLE INITIALLY DEFERRED FOR EACH ROW WHEN ((((((((((((old.mounts IS DISTINCT FROM new.mounts) OR (old.controlstate IS DISTINCT FROM new.controlstate)) OR (old.platformid IS DISTINCT FROM new.platformid)) OR (old.deploymentid IS DISTINCT FROM new.deploymentid)) OR (old.stackid IS DISTINCT FROM new.stackid)) OR (old.dockercontainerid IS DISTINCT FROM new.dockercontainerid)) OR (old.dockernodeid IS DISTINCT FROM new.dockernodeid)) OR (old.composeservicename IS DISTINCT FROM new.composeservicename)) OR (old.projectionstalesince IS DISTINCT FROM new.projectionstalesince)) OR (old.issystem IS DISTINCT FROM new.issystem)) OR (old.isswarmtask IS DISTINCT FROM new.isswarmtask))) EXECUTE FUNCTION dirty_workload_security_check();

CREATE CONSTRAINT TRIGGER member_security_created AFTER INSERT OR DELETE ON containers DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION dirty_workload_security_check();

CREATE TRIGGER platform_security_changed AFTER UPDATE ON platforms FOR EACH ROW WHEN (((((((((old.policyrevision IS DISTINCT FROM new.policyrevision) OR (old.status IS DISTINCT FROM new.status)) OR (old.connectortype IS DISTINCT FROM new.connectortype)) OR (old.address IS DISTINCT FROM new.address)) OR (old.clusterid IS DISTINCT FROM new.clusterid)) OR (((old.platformdescriptor)::jsonb -> 'security'::text) IS DISTINCT FROM ((new.platformdescriptor)::jsonb -> 'security'::text))) OR ((old.platformdescriptor ->> 'daemonId'::text) IS DISTINCT FROM (new.platformdescriptor ->> 'daemonId'::text))) OR ((old.platformdescriptor ->> 'nodeID'::text) IS DISTINCT FROM (new.platformdescriptor ->> 'nodeID'::text)))) EXECUTE FUNCTION dirty_platform_security_checks();

CREATE TRIGGER schedule_agentupdatesettings_change AFTER UPDATE OF schedule ON agentupdatesettings FOR EACH ROW WHEN ((old.schedule IS DISTINCT FROM new.schedule)) EXECUTE FUNCTION notify_resource_schedule('Install', 'family');

CREATE TRIGGER schedule_agentupdatesettings_membership AFTER INSERT OR DELETE ON agentupdatesettings FOR EACH ROW EXECUTE FUNCTION notify_resource_schedule('Install', 'family');

CREATE TRIGGER schedule_backup_run_progress AFTER UPDATE OF status ON backupruns FOR EACH ROW WHEN (((new.trigger = 'Schedule'::text) AND (old.status IS DISTINCT FROM new.status))) EXECUTE FUNCTION notify_resource_schedule('Catalog', 'family');

CREATE TRIGGER schedule_backuppolicies_change AFTER UPDATE OF enabled, archivedat, cron, timezone, backuprepositoryid, name ON backuppolicies FOR EACH ROW WHEN (((old.enabled IS DISTINCT FROM new.enabled) OR (old.archivedat IS DISTINCT FROM new.archivedat) OR (old.cron IS DISTINCT FROM new.cron) OR (old.timezone IS DISTINCT FROM new.timezone) OR (old.backuprepositoryid IS DISTINCT FROM new.backuprepositoryid) OR (old.name IS DISTINCT FROM new.name))) EXECUTE FUNCTION notify_resource_schedule('Backup', 'key');

CREATE TRIGGER schedule_backuppolicies_membership AFTER INSERT OR DELETE ON backuppolicies FOR EACH ROW EXECUTE FUNCTION notify_resource_schedule('Backup', 'key');

CREATE TRIGGER schedule_deployment_platform AFTER UPDATE OF platformid ON deployments FOR EACH ROW WHEN ((old.platformid IS DISTINCT FROM new.platformid)) EXECUTE FUNCTION notify_resource_schedule('Catalog', 'family');

CREATE TRIGGER schedule_deployment_status AFTER UPDATE OF status ON deployments FOR EACH ROW WHEN ((old.status IS DISTINCT FROM new.status)) EXECUTE FUNCTION notify_resource_schedule('Catalog', 'family');

CREATE TRIGGER schedule_deployments_change AFTER UPDATE OF name, spec ON deployments FOR EACH ROW WHEN (((old.name IS DISTINCT FROM new.name) OR (old.spec IS DISTINCT FROM new.spec))) EXECUTE FUNCTION notify_resource_schedule('DeploymentImages', 'family');

CREATE TRIGGER schedule_deployments_membership AFTER INSERT OR DELETE ON deployments FOR EACH ROW EXECUTE FUNCTION notify_resource_schedule('DeploymentImages', 'family');

CREATE TRIGGER schedule_git_refs_change AFTER UPDATE OF lastsyncedat, status ON gitrepositoryrefs FOR EACH ROW WHEN (((old.lastsyncedat IS DISTINCT FROM new.lastsyncedat) OR (old.status IS DISTINCT FROM new.status))) EXECUTE FUNCTION notify_resource_schedule('Git', 'family');

CREATE TRIGGER schedule_git_refs_membership AFTER INSERT OR DELETE ON gitrepositoryrefs FOR EACH ROW EXECUTE FUNCTION notify_resource_schedule('Git', 'family');

CREATE TRIGGER schedule_git_status AFTER UPDATE OF status ON gitrepositories FOR EACH ROW WHEN ((old.status IS DISTINCT FROM new.status)) EXECUTE FUNCTION notify_resource_schedule('Catalog', 'family');

CREATE TRIGGER schedule_gitrepositories_change AFTER UPDATE OF defaultbranch, syncmode, syncintervalminutes, controlstate, onclone, onpull ON gitrepositories FOR EACH ROW WHEN (((old.defaultbranch IS DISTINCT FROM new.defaultbranch) OR (old.syncmode IS DISTINCT FROM new.syncmode) OR (old.syncintervalminutes IS DISTINCT FROM new.syncintervalminutes) OR (old.controlstate IS DISTINCT FROM new.controlstate) OR (old.onclone IS DISTINCT FROM new.onclone) OR (old.onpull IS DISTINCT FROM new.onpull))) EXECUTE FUNCTION notify_resource_schedule('Git', 'family');

CREATE TRIGGER schedule_gitrepositories_membership AFTER INSERT OR DELETE ON gitrepositories FOR EACH ROW EXECUTE FUNCTION notify_resource_schedule('Git', 'family');

CREATE TRIGGER schedule_gitrepositories_name AFTER UPDATE OF name ON gitrepositories FOR EACH ROW WHEN ((old.name IS DISTINCT FROM new.name)) EXECUTE FUNCTION notify_resource_schedule('Catalog', 'family');

CREATE TRIGGER schedule_image_usage AFTER UPDATE OF containers ON images FOR EACH ROW WHEN ((((old.containers > 0) <> (new.containers > 0)) AND (json_array_length(new.tags) > 0))) EXECUTE FUNCTION notify_resource_schedule('Catalog', 'family');

CREATE TRIGGER schedule_images_change AFTER UPDATE OF tags, registryid, platformid, dockerimageid, controlstate ON images FOR EACH ROW WHEN (((old.checkrevision IS DISTINCT FROM new.checkrevision) OR (old.controlstate IS DISTINCT FROM new.controlstate))) EXECUTE FUNCTION notify_resource_schedule('Image', 'family');

CREATE TRIGGER schedule_images_membership AFTER INSERT OR DELETE ON images FOR EACH ROW EXECUTE FUNCTION notify_resource_schedule('Image', 'family');

CREATE TRIGGER schedule_imageupdateregistrygeneration_change AFTER UPDATE OF generation ON imageupdateregistrygeneration FOR EACH ROW WHEN ((old.generation IS DISTINCT FROM new.generation)) EXECUTE FUNCTION notify_resource_schedule('Image', 'family');

CREATE TRIGGER schedule_instancesetupstates_change AFTER UPDATE OF initializedat, updatechecksenabled, updatecheckintervalhours ON instancesetupstates FOR EACH ROW WHEN (((old.initializedat IS DISTINCT FROM new.initializedat) OR (old.updatechecksenabled IS DISTINCT FROM new.updatechecksenabled) OR (old.updatecheckintervalhours IS DISTINCT FROM new.updatecheckintervalhours))) EXECUTE FUNCTION notify_resource_schedule('ReleasePolicy', 'family');

CREATE TRIGGER schedule_instancesetupstates_membership AFTER INSERT OR DELETE ON instancesetupstates FOR EACH ROW EXECUTE FUNCTION notify_resource_schedule('ReleasePolicy', 'family');

CREATE TRIGGER schedule_instanceupdatechecks_change AFTER UPDATE OF lastattempt ON instanceupdatechecks FOR EACH ROW WHEN ((old.lastattempt IS DISTINCT FROM new.lastattempt)) EXECUTE FUNCTION notify_resource_schedule('Release', 'family');

CREATE TRIGGER schedule_instanceupdatechecks_membership AFTER INSERT OR DELETE ON instanceupdatechecks FOR EACH ROW EXECUTE FUNCTION notify_resource_schedule('Release', 'family');

CREATE TRIGGER schedule_platforms_change AFTER UPDATE OF status, platformdescriptor ON platforms FOR EACH ROW WHEN (((old.status IS DISTINCT FROM new.status) OR ((old.platformdescriptor)::jsonb IS DISTINCT FROM (new.platformdescriptor)::jsonb))) EXECUTE FUNCTION notify_resource_schedule('Image', 'family');

CREATE TRIGGER schedule_platforms_membership AFTER INSERT OR DELETE ON platforms FOR EACH ROW EXECUTE FUNCTION notify_resource_schedule('Image', 'family');

CREATE TRIGGER schedule_script_run_progress AFTER UPDATE OF status ON scriptruns FOR EACH ROW WHEN (((new.trigger = 'Schedule'::text) AND (old.status IS DISTINCT FROM new.status))) EXECUTE FUNCTION notify_resource_schedule('Catalog', 'family');

CREATE TRIGGER schedule_scripts_change AFTER UPDATE OF enabled, scheduleenabled, schedulecron, scheduletimezone, timeoutseconds, name ON scripts FOR EACH ROW WHEN (((old.enabled IS DISTINCT FROM new.enabled) OR (old.scheduleenabled IS DISTINCT FROM new.scheduleenabled) OR (old.schedulecron IS DISTINCT FROM new.schedulecron) OR (old.scheduletimezone IS DISTINCT FROM new.scheduletimezone) OR (old.timeoutseconds IS DISTINCT FROM new.timeoutseconds) OR (old.name IS DISTINCT FROM new.name))) EXECUTE FUNCTION notify_resource_schedule('Script', 'key');

CREATE TRIGGER schedule_scripts_membership AFTER INSERT OR DELETE ON scripts FOR EACH ROW EXECUTE FUNCTION notify_resource_schedule('Script', 'key');

CREATE TRIGGER schedule_service_health AFTER UPDATE OF health ON swarmservices FOR EACH ROW WHEN ((old.health IS DISTINCT FROM new.health)) EXECUTE FUNCTION notify_resource_schedule('Catalog', 'family');

CREATE TRIGGER schedule_service_platform AFTER UPDATE OF platformid ON swarmservices FOR EACH ROW WHEN ((old.platformid IS DISTINCT FROM new.platformid)) EXECUTE FUNCTION notify_resource_schedule('Catalog', 'family');

CREATE TRIGGER schedule_services_applied_image AFTER UPDATE OF appliedimagedigest ON swarmservices FOR EACH ROW WHEN ((old.appliedimagedigest IS DISTINCT FROM new.appliedimagedigest)) EXECUTE FUNCTION notify_resource_schedule('Catalog', 'family');

CREATE TRIGGER schedule_services_change AFTER UPDATE OF name, spec ON swarmservices FOR EACH ROW WHEN (((old.name IS DISTINCT FROM new.name) OR (old.spec IS DISTINCT FROM new.spec))) EXECUTE FUNCTION notify_resource_schedule('ServiceImages', 'family');

CREATE TRIGGER schedule_services_membership AFTER INSERT OR DELETE ON swarmservices FOR EACH ROW EXECUTE FUNCTION notify_resource_schedule('ServiceImages', 'family');

CREATE TRIGGER schedule_stack_release_change AFTER UPDATE OF spec, platformid, status ON stackreleases FOR EACH ROW WHEN ((((((((old.platformid IS DISTINCT FROM new.platformid) OR (old.status IS DISTINCT FROM new.status)) OR ((old.spec ->> 'GitRepoId'::text) IS DISTINCT FROM (new.spec ->> 'GitRepoId'::text))) OR ((old.spec ->> 'Branch'::text) IS DISTINCT FROM (new.spec ->> 'Branch'::text))) OR ((old.spec ->> 'CommitSha'::text) IS DISTINCT FROM (new.spec ->> 'CommitSha'::text))) OR ((old.spec ->> 'RegistryId'::text) IS DISTINCT FROM (new.spec ->> 'RegistryId'::text))) OR ((old.spec ->> 'UpdateBehavior'::text) IS DISTINCT FROM (new.spec ->> 'UpdateBehavior'::text)))) EXECUTE FUNCTION notify_stack_release_schedule();

CREATE TRIGGER schedule_stacks_change AFTER UPDATE OF stacksource, currentstackreleaseid ON stacks FOR EACH ROW WHEN (((old.stacksource IS DISTINCT FROM new.stacksource) OR (old.currentstackreleaseid IS DISTINCT FROM new.currentstackreleaseid))) EXECUTE FUNCTION notify_resource_schedule('Git', 'family');

CREATE TRIGGER schedule_stacks_membership AFTER INSERT OR DELETE ON stacks FOR EACH ROW EXECUTE FUNCTION notify_resource_schedule('Git', 'family');

CREATE TRIGGER schedule_stacks_name AFTER UPDATE OF name ON stacks FOR EACH ROW WHEN ((old.name IS DISTINCT FROM new.name)) EXECUTE FUNCTION notify_resource_schedule('Catalog', 'family');

CREATE TRIGGER service_security_changed AFTER UPDATE ON swarmservices FOR EACH ROW WHEN (((((old.dockerserviceid IS DISTINCT FROM new.dockerserviceid) OR (old.dockerversionindex IS DISTINCT FROM new.dockerversionindex)) OR (old.observeddockerversion IS DISTINCT FROM new.observeddockerversion)) OR (old.controlstate IS DISTINCT FROM new.controlstate))) EXECUTE FUNCTION dirty_workload_security_check();

CREATE TRIGGER service_security_created AFTER INSERT ON swarmservices FOR EACH ROW EXECUTE FUNCTION dirty_workload_security_check();

CREATE TRIGGER stack_release_build_references AFTER INSERT OR DELETE OR UPDATE OF spec, id ON stackreleases FOR EACH ROW EXECUTE FUNCTION record_build_spec_ids();

CREATE TRIGGER stack_release_git_check_inputs BEFORE UPDATE OF spec, source ON stackreleases FOR EACH ROW WHEN (((old.spec IS DISTINCT FROM new.spec) OR ((old.source)::jsonb IS DISTINCT FROM (new.source)::jsonb))) EXECUTE FUNCTION advance_stack_git_check_revision();

CREATE TRIGGER stack_security_changed AFTER UPDATE ON stacks FOR EACH ROW WHEN (((((old.currentstackreleaseid IS DISTINCT FROM new.currentstackreleaseid) OR (old.healthappliedplatformid IS DISTINCT FROM new.healthappliedplatformid)) OR (old.lastappliedcontainers IS DISTINCT FROM new.lastappliedcontainers)) OR (old.controlstate IS DISTINCT FROM new.controlstate))) EXECUTE FUNCTION dirty_workload_security_check();

CREATE TRIGGER stack_security_created AFTER INSERT ON stacks FOR EACH ROW EXECUTE FUNCTION dirty_workload_security_check();

CREATE TRIGGER stack_security_release AFTER INSERT ON stackreleases FOR EACH ROW EXECUTE FUNCTION dirty_workload_security_check();

CREATE TRIGGER stack_security_release_changed AFTER UPDATE ON stackreleases FOR EACH ROW WHEN ((old.platformid IS DISTINCT FROM new.platformid)) EXECUTE FUNCTION dirty_workload_security_check();

CREATE TRIGGER stack_security_reserved AFTER INSERT OR DELETE OR UPDATE OF namespace, platformid, applyingreleaseid ON stackswarmnamespacereservations FOR EACH ROW EXECUTE FUNCTION dirty_workload_security_check();

CREATE TRIGGER swarm_member_security_changed AFTER UPDATE ON swarmserviceprojections FOR EACH ROW WHEN ((((((((old.platformid IS DISTINCT FROM new.platformid) OR (old.dockerserviceid IS DISTINCT FROM new.dockerserviceid)) OR (old.versionindex IS DISTINCT FROM new.versionindex)) OR (old.stackid IS DISTINCT FROM new.stackid)) OR (old.swarmserviceid IS DISTINCT FROM new.swarmserviceid)) OR (old.isstale IS DISTINCT FROM new.isstale)) OR (old.ownership IS DISTINCT FROM new.ownership))) EXECUTE FUNCTION dirty_swarm_member_security_check();

CREATE TRIGGER swarm_member_security_created AFTER INSERT OR DELETE ON swarmserviceprojections FOR EACH ROW EXECUTE FUNCTION dirty_swarm_member_security_check();

-- Fk constraints

ALTER TABLE ONLY agentupdateoperations
    ADD CONSTRAINT agentupdateoperations_actorid_fkey FOREIGN KEY (actorid) REFERENCES actors(id);

ALTER TABLE ONLY alertobservationreceipts
    ADD CONSTRAINT alertobservationreceipts_observationid_fkey FOREIGN KEY (observationid) REFERENCES alertobservations(id) ON DELETE CASCADE;

ALTER TABLE ONLY backupdatahelpers
    ADD CONSTRAINT backupdatahelpers_operationid_fkey FOREIGN KEY (operationid) REFERENCES dataexecutorreservations(operationid) ON DELETE CASCADE;

ALTER TABLE ONLY buildcompletionqueue
    ADD CONSTRAINT buildcompletionqueue_buildprojectid_fkey FOREIGN KEY (buildprojectid) REFERENCES buildprojects(id) ON DELETE RESTRICT;

ALTER TABLE ONLY buildcompletionqueue
    ADD CONSTRAINT buildcompletionqueue_buildrunid_fkey FOREIGN KEY (buildrunid) REFERENCES buildruns(id) ON DELETE RESTRICT;

ALTER TABLE ONLY buildexecutorcleanupreceipts
    ADD CONSTRAINT buildexecutorcleanupreceipts_runid_fkey FOREIGN KEY (runid) REFERENCES buildruns(id) ON DELETE CASCADE;

ALTER TABLE ONLY buildexecutorreservations
    ADD CONSTRAINT buildexecutorreservations_daemonid_fkey FOREIGN KEY (daemonid) REFERENCES buildexecutors(daemonid);

ALTER TABLE ONLY buildexecutorreservations
    ADD CONSTRAINT buildexecutorreservations_runid_fkey FOREIGN KEY (runid) REFERENCES buildruns(id);

ALTER TABLE ONLY containerhealthhistorycounters
    ADD CONSTRAINT containerhealthhistorycounters_platformid_fkey FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY containerhealthtransitions
    ADD CONSTRAINT containerhealthtransitions_platformid_fkey FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY containerpolicyfindings
    ADD CONSTRAINT containerpolicyfindings_containerid_fkey FOREIGN KEY (containerid) REFERENCES containers(id) ON DELETE CASCADE;

ALTER TABLE ONLY containerpolicyfindings
    ADD CONSTRAINT containerpolicyfindings_deploymentid_fkey FOREIGN KEY (deploymentid) REFERENCES deployments(id) ON DELETE CASCADE;

ALTER TABLE ONLY containerpolicyfindings
    ADD CONSTRAINT containerpolicyfindings_platformid_fkey FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY containerpolicyfindings
    ADD CONSTRAINT containerpolicyfindings_stackid_fkey FOREIGN KEY (stackid) REFERENCES stacks(id) ON DELETE CASCADE;

ALTER TABLE ONLY dashboards
    ADD CONSTRAINT dashboards_owneractorid_fkey FOREIGN KEY (owneractorid) REFERENCES actors(id) ON DELETE SET NULL;

ALTER TABLE ONLY dataexecutorreservations
    ADD CONSTRAINT dataexecutorreservations_daemonid_fkey FOREIGN KEY (daemonid) REFERENCES buildexecutors(daemonid);

ALTER TABLE ONLY dataexecutorreservations
    ADD CONSTRAINT dataexecutorreservations_platformid_fkey FOREIGN KEY (platformid) REFERENCES platforms(id);

ALTER TABLE ONLY dataexecutorreservations
    ADD CONSTRAINT dataexecutorreservations_repositoryid_fkey FOREIGN KEY (repositoryid) REFERENCES backuprepositories(id);

ALTER TABLE ONLY activityevents
    ADD CONSTRAINT fk_activityevents_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY activityevents
    ADD CONSTRAINT fk_activityevents_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE SET NULL;

ALTER TABLE ONLY actorroles
    ADD CONSTRAINT fk_actorroles_actors_actorid FOREIGN KEY (actorid) REFERENCES actors(id) ON DELETE CASCADE;

ALTER TABLE ONLY actorroles
    ADD CONSTRAINT fk_actorroles_roles_roleid FOREIGN KEY (roleid) REFERENCES roles(id) ON DELETE CASCADE;

ALTER TABLE ONLY actorteammemberships
    ADD CONSTRAINT fk_actorteammemberships_actors_memberactorid FOREIGN KEY (memberactorid) REFERENCES actors(id) ON DELETE CASCADE;

ALTER TABLE ONLY actorteammemberships
    ADD CONSTRAINT fk_actorteammemberships_teams_teamid FOREIGN KEY (teamid) REFERENCES teams(id) ON DELETE CASCADE;

ALTER TABLE ONLY alertchannels
    ADD CONSTRAINT fk_alertchannels_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY alertdeliveryoutbox
    ADD CONSTRAINT fk_alertdeliveryoutbox_alertchannels_alertchannelid FOREIGN KEY (alertchannelid) REFERENCES alertchannels(id) ON DELETE CASCADE;

ALTER TABLE ONLY alertdeliveryoutbox
    ADD CONSTRAINT fk_alertdeliveryoutbox_alertevents_alerteventid FOREIGN KEY (alerteventid) REFERENCES alertevents(id) ON DELETE CASCADE;

ALTER TABLE ONLY alertevents
    ADD CONSTRAINT fk_alertevents_alertrules_alertruleid FOREIGN KEY (alertruleid) REFERENCES alertrules(id) ON DELETE CASCADE;

ALTER TABLE ONLY alertrulechannels
    ADD CONSTRAINT fk_alertrulechannels_alertchannels_alertchannelid FOREIGN KEY (alertchannelid) REFERENCES alertchannels(id) ON DELETE CASCADE;

ALTER TABLE ONLY alertrulechannels
    ADD CONSTRAINT fk_alertrulechannels_alertrules_alertruleid FOREIGN KEY (alertruleid) REFERENCES alertrules(id) ON DELETE CASCADE;

ALTER TABLE ONLY alertrules
    ADD CONSTRAINT fk_alertrules_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY alertrulestates
    ADD CONSTRAINT fk_alertrulestates_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY alertrulestates
    ADD CONSTRAINT fk_alertrulestates_alertrules_alertruleid FOREIGN KEY (alertruleid) REFERENCES alertrules(id) ON DELETE CASCADE;

ALTER TABLE ONLY backuppolicies
    ADD CONSTRAINT fk_backuppolicies_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY backuppolicies
    ADD CONSTRAINT fk_backuppolicies_actors_runasactorid FOREIGN KEY (runasactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY backuppolicies
    ADD CONSTRAINT fk_backuppolicies_backuprepositories_backuprepositoryid FOREIGN KEY (backuprepositoryid) REFERENCES backuprepositories(id) ON DELETE RESTRICT;

ALTER TABLE ONLY backuprepositories
    ADD CONSTRAINT fk_backuprepositories_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY backuprepositories
    ADD CONSTRAINT fk_backuprepositories_secretdefinitions_passwordsecretid FOREIGN KEY (passwordsecretid) REFERENCES secretdefinitions(id) ON DELETE RESTRICT;

ALTER TABLE ONLY backuprepositoryleases
    ADD CONSTRAINT fk_backuprepositoryleases_backuprepositories_backuprepositoryid FOREIGN KEY (backuprepositoryid) REFERENCES backuprepositories(id) ON DELETE CASCADE;

ALTER TABLE ONLY backuprepositoryvalidations
    ADD CONSTRAINT "fk_backuprepositoryvalidations_backuprepositories_backupreposi~" FOREIGN KEY (backuprepositoryid) REFERENCES backuprepositories(id) ON DELETE CASCADE;

ALTER TABLE ONLY backuprepositoryvalidations
    ADD CONSTRAINT fk_backuprepositoryvalidations_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE SET NULL;

ALTER TABLE ONLY backuprestorerunlogs
    ADD CONSTRAINT fk_backuprestorerunlogs_backuprestoreruns_backuprestorerunid FOREIGN KEY (backuprestorerunid) REFERENCES backuprestoreruns(id) ON DELETE CASCADE;

ALTER TABLE ONLY backuprestoreruns
    ADD CONSTRAINT fk_backuprestoreruns_actors_triggeredbyactorid FOREIGN KEY (triggeredbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY backuprestoreruns
    ADD CONSTRAINT fk_backuprestoreruns_backuprepositories_backuprepositoryid FOREIGN KEY (backuprepositoryid) REFERENCES backuprepositories(id) ON DELETE RESTRICT;

ALTER TABLE ONLY backuprestoreruns
    ADD CONSTRAINT fk_backuprestoreruns_backuprunitems_sourcebackuprunitemid FOREIGN KEY (sourcebackuprunitemid) REFERENCES backuprunitems(id) ON DELETE RESTRICT;

ALTER TABLE ONLY backuprestoreruns
    ADD CONSTRAINT fk_backuprestoreruns_backupruns_backuprunid FOREIGN KEY (backuprunid) REFERENCES backupruns(id) ON DELETE RESTRICT;

ALTER TABLE ONLY backuprestoreruns
    ADD CONSTRAINT fk_backuprestoreruns_platforms_targetplatformid FOREIGN KEY (targetplatformid) REFERENCES platforms(id) ON DELETE RESTRICT;

ALTER TABLE ONLY backuprunitems
    ADD CONSTRAINT fk_backuprunitems_backupruns_backuprunid FOREIGN KEY (backuprunid) REFERENCES backupruns(id) ON DELETE CASCADE;

ALTER TABLE ONLY backuprunitems
    ADD CONSTRAINT fk_backuprunitems_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY backuprunlogs
    ADD CONSTRAINT fk_backuprunlogs_backupruns_backuprunid FOREIGN KEY (backuprunid) REFERENCES backupruns(id) ON DELETE CASCADE;

ALTER TABLE ONLY backupruns
    ADD CONSTRAINT fk_backupruns_actors_triggeredbyactorid FOREIGN KEY (triggeredbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY backupruns
    ADD CONSTRAINT fk_backupruns_backuppolicies_backuppolicyid FOREIGN KEY (backuppolicyid) REFERENCES backuppolicies(id) ON DELETE RESTRICT;

ALTER TABLE ONLY backupruns
    ADD CONSTRAINT fk_backupruns_backuprepositories_backuprepositoryid FOREIGN KEY (backuprepositoryid) REFERENCES backuprepositories(id) ON DELETE RESTRICT;

ALTER TABLE ONLY buildagentpools
    ADD CONSTRAINT fk_buildagentpools_actors_controltriggeredby FOREIGN KEY (controltriggeredby) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY buildagentpools
    ADD CONSTRAINT fk_buildagentpools_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY buildprojects
    ADD CONSTRAINT fk_buildprojects_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY buildprojects
    ADD CONSTRAINT fk_buildprojects_buildagentpools_buildagentpoolid FOREIGN KEY (buildagentpoolid) REFERENCES buildagentpools(id) ON DELETE RESTRICT;

ALTER TABLE ONLY buildprojects
    ADD CONSTRAINT fk_buildprojects_gitrepositories_gitrepositoryid FOREIGN KEY (gitrepositoryid) REFERENCES gitrepositories(id) ON DELETE RESTRICT;

ALTER TABLE ONLY buildprojects
    ADD CONSTRAINT fk_buildprojects_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE RESTRICT;

ALTER TABLE ONLY buildprojects
    ADD CONSTRAINT fk_buildprojects_registries_registryid FOREIGN KEY (registryid) REFERENCES registries(id) ON DELETE RESTRICT;

ALTER TABLE ONLY buildrunlogs
    ADD CONSTRAINT fk_buildrunlogs_buildruns_buildrunid FOREIGN KEY (buildrunid) REFERENCES buildruns(id) ON DELETE CASCADE;

ALTER TABLE ONLY buildruns
    ADD CONSTRAINT fk_buildruns_actors_triggeredbyactorid FOREIGN KEY (triggeredbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY buildruns
    ADD CONSTRAINT fk_buildruns_buildprojects_buildprojectid FOREIGN KEY (buildprojectid) REFERENCES buildprojects(id) ON DELETE RESTRICT;

ALTER TABLE ONLY buildruns
    ADD CONSTRAINT fk_buildruns_gitrepositories_gitrepositoryid FOREIGN KEY (gitrepositoryid) REFERENCES gitrepositories(id) ON DELETE RESTRICT;

ALTER TABLE ONLY containers
    ADD CONSTRAINT fk_containers_actors_controltriggeredby FOREIGN KEY (controltriggeredby) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY containers
    ADD CONSTRAINT fk_containers_deployments_deploymentid FOREIGN KEY (deploymentid) REFERENCES deployments(id) ON DELETE SET NULL;

ALTER TABLE ONLY containers
    ADD CONSTRAINT fk_containers_images_imageid FOREIGN KEY (imageid) REFERENCES images(id) ON DELETE SET NULL;

ALTER TABLE ONLY containers
    ADD CONSTRAINT fk_containers_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY containers
    ADD CONSTRAINT fk_containers_stacks_stackid FOREIGN KEY (stackid) REFERENCES stacks(id) ON DELETE SET NULL;

ALTER TABLE ONLY deployments
    ADD CONSTRAINT fk_deployments_actors_controltriggeredby FOREIGN KEY (controltriggeredby) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY deployments
    ADD CONSTRAINT fk_deployments_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY deployments
    ADD CONSTRAINT fk_deployments_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE RESTRICT;

ALTER TABLE ONLY edgeagentenrollments
    ADD CONSTRAINT fk_edgeagentenrollments_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY credentials
    ADD CONSTRAINT fk_credentials_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY gitrepositories
    ADD CONSTRAINT fk_gitrepositories_actors_controltriggeredby FOREIGN KEY (controltriggeredby) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY gitrepositories
    ADD CONSTRAINT fk_gitrepositories_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY gitrepositories
    ADD CONSTRAINT fk_gitrepositories_credentials_credentialid FOREIGN KEY (credentialid) REFERENCES credentials(id) ON DELETE RESTRICT;

ALTER TABLE ONLY gitrepositoryrefs
    ADD CONSTRAINT fk_gitrepositoryrefs_gitrepositories_gitrepositoryid FOREIGN KEY (gitrepositoryid) REFERENCES gitrepositories(id) ON DELETE CASCADE;

ALTER TABLE ONLY images
    ADD CONSTRAINT fk_images_actors_controltriggeredby FOREIGN KEY (controltriggeredby) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY images
    ADD CONSTRAINT fk_images_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY images
    ADD CONSTRAINT fk_images_registries_registryid FOREIGN KEY (registryid) REFERENCES registries(id) ON DELETE SET NULL;

ALTER TABLE ONLY installedlicenses
    ADD CONSTRAINT fk_installedlicenses_actors_installedbyactorid FOREIGN KEY (installedbyactorid) REFERENCES actors(id) ON DELETE SET NULL;

ALTER TABLE ONLY instancesetupstates
    ADD CONSTRAINT fk_instancesetupstates_actors_initialadministratoractorid FOREIGN KEY (initialadministratoractorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY internalsecretvalues
    ADD CONSTRAINT fk_internalsecretvalues_secretdefinitions_secretid FOREIGN KEY (secretid) REFERENCES secretdefinitions(id) ON DELETE CASCADE;

ALTER TABLE ONLY mfachallenges
    ADD CONSTRAINT fk_mfachallenges_users_userid FOREIGN KEY (userid) REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE ONLY mfasetupsessions
    ADD CONSTRAINT fk_mfasetupsessions_users_userid FOREIGN KEY (userid) REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE ONLY oidcexternallogins
    ADD CONSTRAINT fk_oidcexternallogins_oidcproviders_providerid FOREIGN KEY (providerid) REFERENCES oidcproviders(id) ON DELETE CASCADE;

ALTER TABLE ONLY oidcexternallogins
    ADD CONSTRAINT fk_oidcexternallogins_users_userid FOREIGN KEY (userid) REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE ONLY oidcloginstates
    ADD CONSTRAINT fk_oidcloginstates_oidcproviders_providerid FOREIGN KEY (providerid) REFERENCES oidcproviders(id) ON DELETE CASCADE;

ALTER TABLE ONLY oidcproviders
    ADD CONSTRAINT fk_oidcproviders_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY oidcproviders
    ADD CONSTRAINT fk_oidcproviders_roles_defaultroleid FOREIGN KEY (defaultroleid) REFERENCES roles(id) ON DELETE SET NULL;

ALTER TABLE ONLY permissions
    ADD CONSTRAINT fk_permissions_roles_roleid FOREIGN KEY (roleid) REFERENCES roles(id) ON DELETE CASCADE;

ALTER TABLE ONLY platformstats
    ADD CONSTRAINT fk_platformstats_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY refreshtokens
    ADD CONSTRAINT fk_refreshtokens_users_userid FOREIGN KEY (userid) REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE ONLY registries
    ADD CONSTRAINT fk_registries_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY resourcebindings
    ADD CONSTRAINT fk_resourcebindings_secretdefinitions_secretid FOREIGN KEY (secretid) REFERENCES secretdefinitions(id) ON DELETE RESTRICT;

ALTER TABLE ONLY resourcetags
    ADD CONSTRAINT fk_resourcetags_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY resourcetags
    ADD CONSTRAINT fk_resourcetags_tags_tagid FOREIGN KEY (tagid) REFERENCES tags(id) ON DELETE CASCADE;

ALTER TABLE ONLY scriptruns
    ADD CONSTRAINT fk_scriptruns_actors_runasactorid FOREIGN KEY (runasactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY scriptruns
    ADD CONSTRAINT fk_scriptruns_actors_triggeredbyactorid FOREIGN KEY (triggeredbyactorid) REFERENCES actors(id) ON DELETE SET NULL;

ALTER TABLE ONLY scriptruns
    ADD CONSTRAINT fk_scriptruns_scripts_scriptid FOREIGN KEY (scriptid) REFERENCES scripts(id) ON DELETE CASCADE;

ALTER TABLE ONLY scripts
    ADD CONSTRAINT fk_scripts_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY scripts
    ADD CONSTRAINT fk_scripts_actors_runasactorid FOREIGN KEY (runasactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY secretdefinitions
    ADD CONSTRAINT fk_secretdefinitions_secretproviders_providerid FOREIGN KEY (providerid) REFERENCES secretproviders(id) ON DELETE RESTRICT;

ALTER TABLE ONLY serviceaccounts
    ADD CONSTRAINT fk_serviceaccounts_actors_actorid FOREIGN KEY (actorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY serviceaccounttokens
    ADD CONSTRAINT fk_serviceaccounttokens_serviceaccounts_serviceaccountid FOREIGN KEY (serviceaccountid) REFERENCES serviceaccounts(id) ON DELETE RESTRICT;

ALTER TABLE ONLY stackreleases
    ADD CONSTRAINT fk_stackreleases_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY stackreleases
    ADD CONSTRAINT fk_stackreleases_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE RESTRICT;

ALTER TABLE ONLY stackreleases
    ADD CONSTRAINT fk_stackreleases_stacks_stackid FOREIGN KEY (stackid) REFERENCES stacks(id) ON DELETE CASCADE;

ALTER TABLE ONLY stackreleaseswarmresources
    ADD CONSTRAINT fk_stackreleaseswarmresources_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE RESTRICT;

ALTER TABLE ONLY stackreleaseswarmresources
    ADD CONSTRAINT fk_stackreleaseswarmresources_stackreleases_stackreleaseid FOREIGN KEY (stackreleaseid) REFERENCES stackreleases(id) ON DELETE CASCADE;

ALTER TABLE ONLY stackreleasevolumebindings
    ADD CONSTRAINT fk_stackreleasevolumebindings_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE RESTRICT;

ALTER TABLE ONLY stackreleasevolumebindings
    ADD CONSTRAINT fk_stackreleasevolumebindings_stackreleases_stackreleaseid FOREIGN KEY (stackreleaseid) REFERENCES stackreleases(id) ON DELETE CASCADE;

ALTER TABLE ONLY stacks
    ADD CONSTRAINT fk_stacks_actors_controltriggeredby FOREIGN KEY (controltriggeredby) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY stacks
    ADD CONSTRAINT fk_stacks_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY stackswarmnamespacereservations
    ADD CONSTRAINT fk_stackswarmnamespacereservations_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE RESTRICT;

ALTER TABLE ONLY stackswarmnamespacereservations
    ADD CONSTRAINT fk_stackswarmnamespacereservations_stacks_stackid FOREIGN KEY (stackid) REFERENCES stacks(id) ON DELETE CASCADE;

ALTER TABLE ONLY stackwebhookdeployqueue
    ADD CONSTRAINT fk_stackwebhookdeployqueue_gitrepositories_gitrepositoryid FOREIGN KEY (gitrepositoryid) REFERENCES gitrepositories(id) ON DELETE CASCADE;

ALTER TABLE ONLY stackwebhookdeployqueue
    ADD CONSTRAINT fk_stackwebhookdeployqueue_stacks_stackid FOREIGN KEY (stackid) REFERENCES stacks(id) ON DELETE CASCADE;

ALTER TABLE ONLY swarmconfigprojections
    ADD CONSTRAINT fk_swarmconfigprojections_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY swarmnetworkprojections
    ADD CONSTRAINT fk_swarmnetworkprojections_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY swarmnodeagentbootstraps
    ADD CONSTRAINT fk_swarmnodeagentbootstraps_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY swarmnodeagentbootstraps
    ADD CONSTRAINT fk_swarmnodeagentbootstraps_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY swarmnodeagentinstallations
    ADD CONSTRAINT fk_swarmnodeagentinstallations_actors_operationactorid FOREIGN KEY (operationactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY swarmnodeagentinstallations
    ADD CONSTRAINT fk_swarmnodeagentinstallations_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY swarmnodeimageprojections
    ADD CONSTRAINT fk_swarmnodeimageprojections_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY swarmnodenetworkprojections
    ADD CONSTRAINT fk_swarmnodenetworkprojections_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY swarmnodeprojections
    ADD CONSTRAINT fk_swarmnodeprojections_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY swarmnoderuntimeprojectionstates
    ADD CONSTRAINT fk_swarmnoderuntimeprojectionstates_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY swarmnodevolumeprojections
    ADD CONSTRAINT fk_swarmnodevolumeprojections_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY swarmsecretprojections
    ADD CONSTRAINT fk_swarmsecretprojections_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY swarmserviceprojections
    ADD CONSTRAINT fk_swarmserviceprojections_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY swarmserviceprojections
    ADD CONSTRAINT fk_swarmserviceprojections_stacks_stackid FOREIGN KEY (stackid) REFERENCES stacks(id) ON DELETE SET NULL;

ALTER TABLE ONLY swarmservices
    ADD CONSTRAINT fk_swarmservices_actors_controltriggeredby FOREIGN KEY (controltriggeredby) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY swarmservices
    ADD CONSTRAINT fk_swarmservices_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY swarmservices
    ADD CONSTRAINT fk_swarmservices_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE RESTRICT;

ALTER TABLE ONLY swarmtaskprojections
    ADD CONSTRAINT fk_swarmtaskprojections_platforms_platformid FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY tags
    ADD CONSTRAINT fk_tags_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY teams
    ADD CONSTRAINT fk_teams_actors_actorid FOREIGN KEY (actorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY usermfarecoverycodes
    ADD CONSTRAINT fk_usermfarecoverycodes_users_userid FOREIGN KEY (userid) REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE ONLY usermfasettings
    ADD CONSTRAINT fk_usermfasettings_users_userid FOREIGN KEY (userid) REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE ONLY userpreferences
    ADD CONSTRAINT fk_userpreferences_users_userid FOREIGN KEY (userid) REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE ONLY users
    ADD CONSTRAINT fk_users_actors_actorid FOREIGN KEY (actorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY users
    ADD CONSTRAINT fk_users_actors_createdbyactorid FOREIGN KEY (createdbyactorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY hostupdatealertstates
    ADD CONSTRAINT hostupdatealertstates_platformid_fkey FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY imageupdateobservations
    ADD CONSTRAINT imageupdateobservations_imageid_fkey FOREIGN KEY (imageid) REFERENCES images(id) ON DELETE CASCADE;

ALTER TABLE ONLY instancedashboarddefault
    ADD CONSTRAINT instancedashboarddefault_dashboardid_fkey FOREIGN KEY (dashboardid) REFERENCES dashboards(id) ON DELETE CASCADE;

ALTER TABLE ONLY instancerestarts
    ADD CONSTRAINT instancerestarts_activityid_fkey FOREIGN KEY (activityid) REFERENCES activityevents(id) ON DELETE RESTRICT;

ALTER TABLE ONLY instanceupdateeventreceipts
    ADD CONSTRAINT instanceupdateeventreceipts_operationid_fkey FOREIGN KEY (operationid) REFERENCES instanceupdates(id);

ALTER TABLE ONLY jobdiagnosticbuckets
    ADD CONSTRAINT jobdiagnosticbuckets_bootid_fkey FOREIGN KEY (bootid) REFERENCES jobdiagnosticsessions(bootid);

ALTER TABLE ONLY jobdiagnosticevents
    ADD CONSTRAINT jobdiagnosticevents_bootid_fkey FOREIGN KEY (bootid) REFERENCES jobdiagnosticsessions(bootid);

ALTER TABLE ONLY personaldashboarddefaults
    ADD CONSTRAINT personaldashboarddefaults_actorid_fkey FOREIGN KEY (actorid) REFERENCES actors(id) ON DELETE CASCADE;

ALTER TABLE ONLY personaldashboarddefaults
    ADD CONSTRAINT personaldashboarddefaults_dashboardid_fkey FOREIGN KEY (dashboardid) REFERENCES dashboards(id) ON DELETE CASCADE;

ALTER TABLE platformgaugerollups
    ADD CONSTRAINT platformgaugerollups_sourceid_fkey FOREIGN KEY (sourceid) REFERENCES platformhistorysources(id) ON DELETE CASCADE;

ALTER TABLE ONLY platformhistorysources
    ADD CONSTRAINT platformhistorysources_platformid_fkey FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE platformiocoarserollups
    ADD CONSTRAINT platformiocoarserollups_sourceid_fkey FOREIGN KEY (sourceid) REFERENCES platformhistorysources(id) ON DELETE CASCADE;

ALTER TABLE platformiorollups
    ADD CONSTRAINT platformiorollups_sourceid_fkey FOREIGN KEY (sourceid) REFERENCES platformhistorysources(id) ON DELETE CASCADE;

ALTER TABLE ONLY platformnodeiostats
    ADD CONSTRAINT platformnodeiostats_platformid_fkey FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY resourcecopies
    ADD CONSTRAINT resourcecopies_actorid_fkey FOREIGN KEY (actorid) REFERENCES actors(id) ON DELETE RESTRICT;

ALTER TABLE ONLY resourcecopies
    ADD CONSTRAINT resourcecopies_platformid_fkey FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE RESTRICT;

ALTER TABLE ONLY resourcecopyrestores
    ADD CONSTRAINT resourcecopyrestores_copyid_fkey FOREIGN KEY (copyid) REFERENCES resourcecopies(id) ON DELETE RESTRICT;

ALTER TABLE ONLY resourcecopyrestores
    ADD CONSTRAINT resourcecopyrestores_restoreid_fkey FOREIGN KEY (restoreid) REFERENCES backuprestoreruns(id) ON DELETE RESTRICT;

ALTER TABLE ONLY scriptexecutorreservations
    ADD CONSTRAINT scriptexecutorreservations_daemonid_fkey FOREIGN KEY (daemonid) REFERENCES buildexecutors(daemonid);

ALTER TABLE ONLY scriptexecutorreservations
    ADD CONSTRAINT scriptexecutorreservations_runid_fkey FOREIGN KEY (runid) REFERENCES scriptruns(id);

ALTER TABLE ONLY secretusegrants
    ADD CONSTRAINT secretusegrants_secretid_fkey FOREIGN KEY (secretid) REFERENCES secretdefinitions(id) ON DELETE CASCADE;

ALTER TABLE ONLY stackfilerevisions
    ADD CONSTRAINT stackfilerevisions_stackid_fkey FOREIGN KEY (stackid) REFERENCES stacks(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE ONLY stackfilesets
    ADD CONSTRAINT stackfilesets_stackid_fkey FOREIGN KEY (stackid) REFERENCES stacks(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE ONLY statisticsowners
    ADD CONSTRAINT statisticsowners_deploymentid_fkey FOREIGN KEY (deploymentid) REFERENCES deployments(id) ON DELETE CASCADE;

ALTER TABLE ONLY statisticsowners
    ADD CONSTRAINT statisticsowners_sourceid_fkey FOREIGN KEY (sourceid) REFERENCES statisticssources(id) ON DELETE CASCADE;

ALTER TABLE ONLY statisticsowners
    ADD CONSTRAINT statisticsowners_stackid_fkey FOREIGN KEY (stackid) REFERENCES stacks(id) ON DELETE CASCADE;

ALTER TABLE statisticsrollups
    ADD CONSTRAINT statisticsrollups_ownerid_fkey FOREIGN KEY (ownerid) REFERENCES statisticsowners(id) ON DELETE SET NULL;

ALTER TABLE statisticsrollups
    ADD CONSTRAINT statisticsrollups_sourceid_fkey FOREIGN KEY (sourceid) REFERENCES statisticssources(id) ON DELETE CASCADE;

ALTER TABLE statisticssamples
    ADD CONSTRAINT statisticssamples_ownerid_fkey FOREIGN KEY (ownerid) REFERENCES statisticsowners(id) ON DELETE SET NULL;

ALTER TABLE statisticssamples
    ADD CONSTRAINT statisticssamples_sourceid_fkey FOREIGN KEY (sourceid) REFERENCES statisticssources(id) ON DELETE CASCADE;

ALTER TABLE ONLY statisticssources
    ADD CONSTRAINT statisticssources_platformid_fkey FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY workloadassessments
    ADD CONSTRAINT workloadassessments_deploymentid_fkey FOREIGN KEY (deploymentid) REFERENCES deployments(id) ON DELETE CASCADE;

ALTER TABLE ONLY workloadassessments
    ADD CONSTRAINT workloadassessments_platformid_fkey FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY workloadassessments
    ADD CONSTRAINT workloadassessments_stackid_fkey FOREIGN KEY (stackid) REFERENCES stacks(id) ON DELETE CASCADE;

ALTER TABLE ONLY workloadassessments
    ADD CONSTRAINT workloadassessments_swarmserviceid_fkey FOREIGN KEY (swarmserviceid) REFERENCES swarmservices(id) ON DELETE CASCADE;

ALTER TABLE ONLY workloadconfigfiles
    ADD CONSTRAINT workloadconfigfiles_deploymentid_fkey FOREIGN KEY (deploymentid) REFERENCES deployments(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE ONLY workloadconfigfiles
    ADD CONSTRAINT workloadconfigfiles_swarmserviceid_fkey FOREIGN KEY (swarmserviceid) REFERENCES swarmservices(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE ONLY workloadsecuritychecks
    ADD CONSTRAINT workloadsecuritychecks_deploymentid_fkey FOREIGN KEY (deploymentid) REFERENCES deployments(id) ON DELETE CASCADE;

ALTER TABLE ONLY workloadsecuritychecks
    ADD CONSTRAINT workloadsecuritychecks_platformid_fkey FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY workloadsecuritychecks
    ADD CONSTRAINT workloadsecuritychecks_stackid_fkey FOREIGN KEY (stackid) REFERENCES stacks(id) ON DELETE CASCADE;

ALTER TABLE ONLY workloadsecuritychecks
    ADD CONSTRAINT workloadsecuritychecks_swarmserviceid_fkey FOREIGN KEY (swarmserviceid) REFERENCES swarmservices(id) ON DELETE CASCADE;

ALTER TABLE ONLY workloadsecurityoverrides
    ADD CONSTRAINT workloadsecurityoverrides_deploymentid_fkey FOREIGN KEY (deploymentid) REFERENCES deployments(id) ON DELETE CASCADE;

ALTER TABLE ONLY workloadsecurityoverrides
    ADD CONSTRAINT workloadsecurityoverrides_platformid_fkey FOREIGN KEY (platformid) REFERENCES platforms(id) ON DELETE CASCADE;

ALTER TABLE ONLY workloadsecurityoverrides
    ADD CONSTRAINT workloadsecurityoverrides_stackid_fkey FOREIGN KEY (stackid) REFERENCES stacks(id) ON DELETE CASCADE;

ALTER TABLE ONLY workloadsecurityoverrides
    ADD CONSTRAINT workloadsecurityoverrides_swarmserviceid_fkey FOREIGN KEY (swarmserviceid) REFERENCES swarmservices(id) ON DELETE CASCADE;

ALTER TABLE registries ADD CONSTRAINT fk_registries_credentials_credentialid
    FOREIGN KEY (credentialid) REFERENCES credentials(id) ON DELETE RESTRICT;
CREATE INDEX ix_registries_credentialid ON registries (credentialid);

-- Create hot partitions relative to the installation date.
DO $$ DECLARE d bigint; today bigint := floor(extract(epoch FROM now())/86400)::bigint;
BEGIN
    FOR d IN today-8..today+2 LOOP
        PERFORM statistics_partition('statisticssamples',d);
        PERFORM statistics_partition('statisticsrollups',d);
        PERFORM statistics_partition('platformgaugerollups',d);
        PERFORM statistics_partition('platformiorollups',d);
        PERFORM statistics_partition('platformiocoarserollups',d);
    END LOOP;
END $$;

-- Keep association changes independent of metadata edits and material rotation.
CREATE FUNCTION advance_association() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.associationversion := OLD.associationversion + 1;
    RETURN NEW;
END $$;
CREATE TRIGGER git_association BEFORE UPDATE ON gitrepositories
    FOR EACH ROW WHEN (OLD.credentialid IS DISTINCT FROM NEW.credentialid OR OLD.url IS DISTINCT FROM NEW.url)
    EXECUTE FUNCTION advance_association();
CREATE TRIGGER registry_association BEFORE UPDATE ON registries
    FOR EACH ROW WHEN (OLD.credentialid IS DISTINCT FROM NEW.credentialid
        OR OLD.registryhost IS DISTINCT FROM NEW.registryhost
        OR OLD.configuration::jsonb IS DISTINCT FROM NEW.configuration::jsonb
        OR (OLD.status='Disabled') IS DISTINCT FROM (NEW.status='Disabled'))
    EXECUTE FUNCTION advance_association();

CREATE FUNCTION invalidate_credential_images() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE images i SET checkrevision=checkrevision+1, nextupdatecheck='-infinity'
    WHERE i.registryid IN (SELECT id FROM registries WHERE credentialid=NEW.id)
       OR i.id IN (SELECT o.imageid FROM imageupdateobservations o
                   JOIN registries r ON r.id=o.registrykey WHERE r.credentialid=NEW.id);
    IF FOUND THEN
        PERFORM pg_notify('citadel_schedules', 'Image');
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER credential_material_change AFTER UPDATE ON credentials
    FOR EACH ROW WHEN (OLD.materialrevision IS DISTINCT FROM NEW.materialrevision AND NEW.usage='Registry')
    EXECUTE FUNCTION invalidate_credential_images();

-- Default resources and access grants

INSERT INTO actors (id, isenabled, type) VALUES ('00000000-0000-0000-0000-000000000001', true, 'System');

INSERT INTO actors (id, isenabled, type) VALUES ('00000000-0000-0000-0000-000000000003', true, 'Team');

INSERT INTO roles (id, name, roletype) VALUES ('30000000-0000-0000-0000-000000000001', 'Admin', 'System');

INSERT INTO roles (id, name, roletype) VALUES ('30000000-0000-0000-0000-000000000002', 'Operator', 'System');

INSERT INTO roles (id, name, roletype) VALUES ('30000000-0000-0000-0000-000000000003', 'Viewer', 'System');

INSERT INTO actorroles (actorid, roleid) VALUES ('00000000-0000-0000-0000-000000000003', '30000000-0000-0000-0000-000000000002');

INSERT INTO teams (id, actorid, name) VALUES ('20000000-0000-0000-0000-000000000001', '00000000-0000-0000-0000-000000000003', 'Operators');

INSERT INTO agentupdatesettings (id, schedule, release, checkerror, observations, lastscheduledminute, availability) VALUES (1, '{"cron": "0 3 * * *", "enabled": false, "targets": [], "timeZone": "UTC", "includeCore": false}', NULL, NULL, '[]', NULL, NULL);

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000001', 300, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'CPU > 90% - Platform', '[]', 3, 'Critical', 'Enabled', 90, 'PlatformCpuHigh');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000002', 300, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'RAM > 90% - Platform', '[]', 3, 'Critical', 'Enabled', 90, 'PlatformRamHigh');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000003', 600, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Platform Unreachable', '[]', NULL, 'Critical', 'Enabled', NULL, 'PlatformUnreachable');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000004', 3600, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Platform Version Mismatch', '[]', NULL, 'Warning', 'Enabled', NULL, 'PlatformVersionMismatch');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000005', NULL, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Unmanaged Container Created', '[]', NULL, 'Info', 'Enabled', NULL, 'UnmanagedContainerCreated');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000006', 86400, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Image Update Available - Deployment', '[]', NULL, 'Info', 'Enabled', NULL, 'DeploymentImageUpdateAvailable');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000007', NULL, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Auto Deploy Failed - Deployment', '[]', NULL, 'Critical', 'Enabled', NULL, 'DeploymentAutoDeployFailed');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000008', NULL, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Deployment Auto Updated', '[]', NULL, 'Info', 'Enabled', NULL, 'DeploymentAutoUpdated');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000009', 86400, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Image Update Available - Stack', '[]', NULL, 'Info', 'Enabled', NULL, 'StackImageUpdateAvailable');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-00000000000a', NULL, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Auto Deploy Failed - Stack', '[]', NULL, 'Critical', 'Enabled', NULL, 'StackAutoDeployFailed');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-00000000000b', NULL, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Stack Auto Updated', '[]', NULL, 'Info', 'Enabled', NULL, 'StackAutoUpdated');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-00000000000c', 300, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Stack Drift Detected', '[]', NULL, 'Warning', 'Enabled', NULL, 'StackDriftDetected');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-00000000000d', NULL, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Stack Service Auto Updated', '[]', NULL, 'Info', 'Enabled', NULL, 'StackServiceAutoUpdated');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-00000000000e', NULL, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Auto Deploy Failed - Stack Service', '[]', NULL, 'Critical', 'Enabled', NULL, 'StackServiceAutoDeployFailed');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-00000000000f', 300, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Webhook Authentication Failed', '[]', NULL, 'Warning', 'Enabled', NULL, 'WebhookAuthenticationFailed');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000010', 300, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Webhook Dispatch Failed', '[]', NULL, 'Warning', 'Enabled', NULL, 'WebhookDispatchFailed');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000011', 300, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'CPU > 80% - Platform', '[]', 3, 'Warning', 'Enabled', 80, 'PlatformCpuHigh');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000012', 300, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Webhook Sync Failed - Git Repository', '[]', NULL, 'Warning', 'Enabled', NULL, 'WebhookGitRepoSyncFailed');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000013', 300, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Webhook Deploy Failed - Git Stack', '[]', NULL, 'Critical', 'Enabled', NULL, 'WebhookStackGitDeployFailed');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000014', NULL, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Stack Drift Auto Reconciled', '[]', NULL, 'Info', 'Enabled', NULL, 'StackDriftAutoReconciled');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000015', 86400, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Git Update Available - Stack', '[]', NULL, 'Info', 'Enabled', NULL, 'StackGitUpdateAvailable');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000016', NULL, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Git Stack Auto Updated', '[]', NULL, 'Info', 'Enabled', NULL, 'StackGitAutoUpdated');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000017', NULL, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Git Auto Deploy Failed - Stack', '[]', NULL, 'Critical', 'Enabled', NULL, 'StackGitAutoDeployFailed');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000018', NULL, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Script Run Failed', '[]', NULL, 'Critical', 'Enabled', NULL, 'ScriptRunFailed');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000019', NULL, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'License Entered Grace Period', '[]', NULL, 'Warning', 'Enabled', NULL, 'LicenseEnteredGracePeriod');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-00000000001a', NULL, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'License Expired', '[]', NULL, 'Critical', 'Enabled', NULL, 'LicenseExpired');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-00000000001b', NULL, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Build Run Failed', '[]', NULL, 'Critical', 'Enabled', NULL, 'BuildRunFailed');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-00000000001d', NULL, CURRENT_TIMESTAMP, '00000000-0000-0000-0000-000000000001', 'Enabled build pool unavailable for 90 seconds.', '[]', 'Build Pool Unavailable', '[]', NULL, 'Warning', 'Enabled', 90, 'BuildAgentPoolUnavailable');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-00000000001c', NULL, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Operation Failed - Swarm Service', '[]', NULL, 'Critical', 'Enabled', NULL, 'SwarmServiceOperationFailed');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000022', 300, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'RAM > 80% - Platform', '[]', 3, 'Warning', 'Enabled', 80, 'PlatformRamHigh');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000023', 300, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Disk > 70% - Platform', '[]', 3, 'Warning', 'Enabled', 70, 'PlatformDiskHigh');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000024', 300, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Disk > 90% - Platform', '[]', 3, 'Critical', 'Enabled', 90, 'PlatformDiskHigh');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000030', NULL, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Backup Run Failed', '[]', NULL, 'Critical', 'Enabled', NULL, 'BackupRunFailed');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000025', NULL, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Core Update Available', '[]', NULL, 'Info', 'Enabled', NULL, 'CoreUpdateAvailable');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000026', NULL, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Agent Updates Available', '[]', NULL, 'Info', 'Enabled', NULL, 'AgentUpdatesAvailable');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000027', NULL, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Host security updates available', '[]', NULL, 'Warning', 'Enabled', NULL, 'PlatformHostSecurityUpdatesAvailable');

INSERT INTO alertrules (id, cooldownseconds, createdat, createdbyactorid, description, limitedto, name, quiethours, requiredmatches, severity, status, threshold, type) VALUES ('019d0000-0001-7000-8001-000000000028', NULL, '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', NULL, '[]', 'Host update checks stale', '[]', NULL, 'Warning', 'Disabled', NULL, 'PlatformHostUpdateChecksStale');

INSERT INTO registries (id, configuration, createdat, createdbyactorid, description, name, registryhost, status) VALUES ('00000000-0000-0000-0000-000000000100', '{
    "$type": "DockerHub"
}', '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', 'Public Docker Hub Registry', 'Docker Hub', 'hub.docker.com', 'Active');

INSERT INTO imageupdateregistrygeneration (singleton, generation) VALUES (true, 0);

INSERT INTO instancesetupstates (id, updatechecksenabled, mfapolicy, createdat, initialadministratoractorid, initializedat, updatedat, updatecheckintervalhours, instanceconfiguration, updateregistrationdeferred) VALUES (1, true, 'Optional', '2026-01-01 00:00:00+00', NULL, NULL, '2026-01-01 00:00:00+00', 6, '{}', false);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('00389706-8a88-9cfa-583a-1d4b7d2ce63a', 4, 20, '30000000-0000-0000-0000-000000000001', 39);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('030c8f34-4447-d6b0-bc28-62b9626999c7', 1, 1, '30000000-0000-0000-0000-000000000003', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('077b64cb-9dc8-4ac2-be0a-81550b977042', 1, 19, '30000000-0000-0000-0000-000000000003', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('07b143ad-6b02-c7ff-3d7d-48af137b2bbc', 2, 0, '30000000-0000-0000-0000-000000000002', 27);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('0d39d935-1b2b-bf74-bfb3-51d40c4cfc56', 1, 20, '30000000-0000-0000-0000-000000000003', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('102eae03-0582-a53c-2287-ce55c2f222a8', 2, 16, '30000000-0000-0000-0000-000000000002', 128);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('197f429f-cbe9-0e6c-239b-2f24196ec817', 2, 2, '30000000-0000-0000-0000-000000000002', 103);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('2d9c5d81-bce2-e0a6-004b-138d3ac0a4a9', 4, 3, '30000000-0000-0000-0000-000000000001', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('361e1bf8-ef0f-1409-9137-6fa885696a19', 4, 7, '30000000-0000-0000-0000-000000000001', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('378efbb8-bac7-1928-e93a-7d152a50b3b6', 1, 15, '30000000-0000-0000-0000-000000000003', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('440deb9d-ace8-5e15-ef80-3a42f11a0c42', 4, 10, '30000000-0000-0000-0000-000000000001', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('51ac9abd-9f17-8530-e1a4-8fe69e44ac1d', 4, 1, '30000000-0000-0000-0000-000000000001', 55);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('611400ed-eed0-2a88-49d3-02354e25f43c', 2, 19, '30000000-0000-0000-0000-000000000002', 4);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('6128787e-901d-f15b-c094-054be267a6c8', 1, 16, '30000000-0000-0000-0000-000000000003', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('645b4c54-7937-2180-7186-be24ac6bf330', 4, 5, '30000000-0000-0000-0000-000000000001', 6144);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('656ccf45-65a9-33b3-de65-d18d5988151a', 4, 12, '30000000-0000-0000-0000-000000000001', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('662623f3-aa3b-220d-546b-971d2947f7cd', 2, 13, '30000000-0000-0000-0000-000000000002', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('677df0f0-2ce5-4b25-76ad-eb4e21f0748d', 4, 17, '30000000-0000-0000-0000-000000000001', 768);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('6a2b1742-029b-d0df-1d2a-1d0aa1ed9a3f', 1, 18, '30000000-0000-0000-0000-000000000003', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('7125b1ec-d593-d356-f559-c4655a392c31', 2, 1, '30000000-0000-0000-0000-000000000002', 55);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('7cb0a723-f754-2be2-38fa-8d151c2e1c7f', 2, 15, '30000000-0000-0000-0000-000000000002', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('86dadd60-fced-3dcd-cdbe-8d262bec7d22', 2, 5, '30000000-0000-0000-0000-000000000002', 2048);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('8b91dc54-cf72-44f6-0505-3c426552df35', 4, 14, '30000000-0000-0000-0000-000000000001', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('9042fcd7-44f2-8a16-dca9-2fabdba5a0bc', 1, 17, '30000000-0000-0000-0000-000000000003', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('909763b4-50a0-e1c7-6df1-61add076910c', 1, 2, '30000000-0000-0000-0000-000000000003', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('936632a5-4e74-0a17-fb8e-497c960c3005', 1, 0, '30000000-0000-0000-0000-000000000003', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('94717f37-cc1a-de60-9bca-dc6379444bfb', 1, 5, '30000000-0000-0000-0000-000000000003', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('97597a3e-c415-667b-039a-a7a287daefea', 1, 4, '30000000-0000-0000-0000-000000000003', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('987e89d0-2c8f-87d8-830f-7461a7db392e', 4, 4, '30000000-0000-0000-0000-000000000001', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('9b075e03-6326-7b95-ae78-2b296990ce26', 2, 4, '30000000-0000-0000-0000-000000000002', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('9e0c1481-c640-3182-c9a0-4687ef91bd6a', 4, 13, '30000000-0000-0000-0000-000000000001', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('a3cd7182-baa1-324f-79f0-3a04d7647032', 4, 11, '30000000-0000-0000-0000-000000000001', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('b2298835-c351-7367-ad8d-e5884be235f3', 2, 12, '30000000-0000-0000-0000-000000000002', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('b3abb382-80da-8170-b011-05af044e7908', 2, 3, '30000000-0000-0000-0000-000000000002', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('b83ca9a1-2725-6927-8cd6-99b0fe489c44', 4, 21, '30000000-0000-0000-0000-000000000001', 6144);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('ba1393e4-1090-990e-aee3-a3e36ede0fee', 4, 16, '30000000-0000-0000-0000-000000000001', 128);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('c472d905-c03c-a9a8-0527-c2b540274078', 2, 18, '30000000-0000-0000-0000-000000000002', 4);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('d1af8dbf-ef7d-d81d-33f9-e3be5ee72243', 4, 18, '30000000-0000-0000-0000-000000000001', 4);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('d5fa8563-b0a2-4f11-7e16-7c1877e43dda', 4, 6, '30000000-0000-0000-0000-000000000001', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('dbb104e4-d7e2-5173-b0b2-6d1519c2f682', 4, 8, '30000000-0000-0000-0000-000000000001', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('de0d45da-a297-0302-9357-99247a89afe2', 4, 0, '30000000-0000-0000-0000-000000000001', 1051);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('e04cd0d3-47bf-2d28-e099-c7a9b61e3875', 1, 3, '30000000-0000-0000-0000-000000000003', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('e89ccf24-0132-149c-c8bc-33265af98ed8', 1, 12, '30000000-0000-0000-0000-000000000003', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('e9b46175-cc60-8d02-1dbd-ddf7f907eb16', 4, 15, '30000000-0000-0000-0000-000000000001', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('f1633935-71e7-32f3-4264-d7120dcf22f1', 1, 13, '30000000-0000-0000-0000-000000000003', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('f2552404-ef60-5f22-0eaf-fd7db21f2579', 2, 17, '30000000-0000-0000-0000-000000000002', 768);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('f2c76082-b7aa-7bea-bb5f-d22de2632a62', 2, 20, '30000000-0000-0000-0000-000000000002', 39);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('f5794228-f6b6-84fa-4fa3-7324decd3402', 4, 19, '30000000-0000-0000-0000-000000000001', 4);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('fbb8ef70-2ec3-134f-0c18-1533173d5849', 4, 9, '30000000-0000-0000-0000-000000000001', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions) VALUES ('fd0c028a-8225-0f65-8a7b-cb058f29c740', 4, 2, '30000000-0000-0000-0000-000000000001', 103);

INSERT INTO tags (id, color, createdat, createdbyactorid, name, normalizedname, updatedat) VALUES ('40000000-0000-0000-0000-000000000001', '#6b21a8', '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', 'System', 'system', '2026-01-01 00:00:00+00');

INSERT INTO tags (id, color, createdat, createdbyactorid, name, normalizedname, updatedat) VALUES ('40000000-0000-0000-0000-000000000002', '#f87171', '2026-01-01 00:00:00+00', '00000000-0000-0000-0000-000000000001', 'Prod', 'prod', '2026-01-01 00:00:00+00');

ALTER TABLE instancesetupstates ALTER COLUMN id RESTART WITH 2;

WITH example AS (
    INSERT INTO dashboards (id, name, visibility, configuration)
    VALUES (gen_random_uuid(), 'Overview', 'InstanceShared', '{
        "schemaVersion": 2,
        "rangeMinutes": 60,
        "tags": [],
        "widgets": [
            {
                "id": "a3072200-ea4f-4dc9-b68a-befac4aad24b",
                "title": "Fleet summary",
                "layout": {"x": 0, "y": 0, "w": 12, "h": 2},
                "settings": {"kind": "FleetSummary", "measures": ["Platforms", "Workloads", "Alerts"]}
            },
            {
                "id": "f714c882-29dc-4e4c-9b65-af4ed73aef7b",
                "title": "Needs attention",
                "layout": {"x": 0, "y": 2, "w": 7, "h": 5},
                "settings": {"kind": "NeedsAttention", "kinds": [], "limit": 5, "tab": "All"}
            },
            {
                "id": "931c66a9-89dd-4174-824d-ad80d87be00c",
                "title": "Deployment state",
                "layout": {"x": 7, "y": 2, "w": 5, "h": 5},
                "settings": {"kind": "ResourceState", "resourceKind": "Deployment"}
            },
            {
                "id": "35f95c9c-fefd-4a3b-9b0d-a6239aee0214",
                "title": "Recent activity",
                "layout": {"x": 0, "y": 7, "w": 12, "h": 5},
                "settings": {"kind": "RecentActivity", "limit": 5}
            }
        ]
    }'::jsonb)
    RETURNING id
)
INSERT INTO instancedashboarddefault (dashboardid)
SELECT id FROM example;

-- BEGIN RESTORE SECRET USE GRANTS
INSERT INTO secretusegrants SELECT DISTINCT secretid, scope, COALESCE(resourceid, '00000000-0000-0000-0000-000000000000'::uuid)
FROM resourcebindings WHERE secretid IS NOT NULL ON CONFLICT DO NOTHING;
INSERT INTO secretusegrants SELECT passwordsecretid, 'BackupRepository', id FROM backuprepositories ON CONFLICT DO NOTHING;
INSERT INTO secretusegrants SELECT (spec->>field)::uuid, 'BackupRepository', id FROM backuprepositories,
unnest(ARRAY['accessKeySecretId','secretKeySecretId','sessionTokenSecretId']) field
WHERE spec->>field IS NOT NULL ON CONFLICT DO NOTHING;
INSERT INTO secretusegrants SELECT (secret->>'secretId')::uuid, 'Build', project.id
FROM buildprojects project, jsonb_array_elements(project.buildsecrets) secret
WHERE EXISTS (SELECT 1 FROM secretdefinitions WHERE id=(secret->>'secretId')::uuid) ON CONFLICT DO NOTHING;
-- External definitions are created by the global binding administrator.
INSERT INTO secretusegrants SELECT id, 'Global', '00000000-0000-0000-0000-000000000000'::uuid
FROM secretdefinitions WHERE providertype='VaultCompatibleKvV2' ON CONFLICT DO NOTHING;
-- END RESTORE SECRET USE GRANTS

DO $$
BEGIN
    IF EXISTS (SELECT FROM secretproviders) THEN
        RAISE EXCEPTION 'This catalog requires an empty Vault provider store';
    END IF;
END $$;

ALTER TABLE credentials DROP CONSTRAINT credential_method,
    ADD COLUMN mountpath text,
    ADD CONSTRAINT credential_method CHECK (
        (usage = 'Git' AND method IN ('Basic','Token','SshKey')) OR
        (usage = 'Registry' AND method IN ('DockerHub','GitHub','Custom')) OR
        (usage = 'SecretProvider' AND method = 'VaultKvV2')),
    ADD CONSTRAINT credential_mount CHECK (
        (method = 'VaultKvV2' AND mountpath IS NOT NULL AND mountpath <> '') OR
        (method <> 'VaultKvV2' AND mountpath IS NULL)),
    ADD CONSTRAINT credential_id_method UNIQUE (id, method);

ALTER TABLE secretdefinitions DROP CONSTRAINT fk_secretdefinitions_secretproviders_providerid;
ALTER TABLE secretdefinitions RENAME COLUMN providerid TO credentialid;
ALTER INDEX ix_secretdefinitions_providerid RENAME TO ix_secretdefinitions_credentialid;
ALTER TABLE secretdefinitions
    ADD COLUMN credentialmethod text GENERATED ALWAYS AS
        (CASE WHEN providertype='VaultCompatibleKvV2' THEN 'VaultKvV2' END) STORED,
    ADD CONSTRAINT fk_secret_credential FOREIGN KEY(credentialid,credentialmethod)
        REFERENCES credentials(id,method) ON DELETE RESTRICT,
    ADD CONSTRAINT definition_source CHECK (
        (providertype='InternalEncrypted' AND credentialid IS NULL AND externalpath IS NULL
            AND externalkey IS NULL AND externalversion IS NULL) OR
        (providertype='VaultCompatibleKvV2' AND credentialid IS NOT NULL
            AND nullif(externalpath,'') IS NOT NULL AND nullif(externalkey,'') IS NOT NULL
            AND (externalversion IS NULL OR externalversion>0)));

DROP INDEX ix_resourcebindings_scope_name_global;
DROP INDEX ix_resourcebindings_scope_resourceid_name;
DROP INDEX ix_resourcebindings_global_lower_name;
CREATE UNIQUE INDEX ix_resourcebindings_global_lower_name ON resourcebindings (lower(name))
    WHERE scope='Global' AND resourceid IS NULL;
CREATE UNIQUE INDEX ix_resourcebindings_local_lower_name ON resourcebindings (scope,resourceid,lower(name))
    WHERE resourceid IS NOT NULL;
ALTER TABLE resourcebindings ADD CONSTRAINT binding_target CHECK ((scope='Global')=(resourceid IS NULL)),
    ADD CONSTRAINT binding_delivery CHECK (targetpath IS NULL AND
        (secretdeliverymode IS NULL OR secretdeliverymode='EnvironmentVariable'));

ALTER TABLE secretdefinitions ADD COLUMN isinline boolean NOT NULL DEFAULT false;
ALTER TABLE secretusegrants ADD COLUMN consumerowned boolean NOT NULL DEFAULT false;
CREATE INDEX ix_secretusegrants_target ON secretusegrants (scope, resourceid, secretid);

CREATE OR REPLACE FUNCTION workload_binding_sources(workload text, owner_id uuid, keys text[]) RETURNS TABLE(id uuid, name text, kind text, scope text, value text, secretid uuid, secretdeliverymode text, targetpath text, allowed boolean, revision jsonb)
    LANGUAGE sql STABLE
    AS $$
    -- Keep the keyed global lookup indexable even with a generic plan. Only discovery
    -- passes NULL keys. Choose the winner before checking grants or reading metadata.
    WITH candidates AS (
        SELECT * FROM resourcebindings WHERE scope=workload AND resourceid=owner_id
          AND (keys IS NULL OR lower(name)=ANY(keys))
        UNION ALL
        SELECT * FROM resourcebindings WHERE scope='Global' AND resourceid IS NULL
          AND lower(name)=ANY(keys)
        UNION ALL
        SELECT * FROM resourcebindings WHERE scope='Global' AND resourceid IS NULL AND keys IS NULL
    ), winners AS (
        SELECT DISTINCT ON (lower(name)) * FROM candidates
        ORDER BY lower(name), (scope='Global'), createdat DESC, id DESC
    )
    SELECT b.id,b.name,b.kind,b.scope,b.value,b.secretid,b.secretdeliverymode,b.targetpath,
           b.secretid IS NULL OR EXISTS (
               SELECT 1 FROM secretusegrants g WHERE g.secretid=b.secretid
                 AND ((g.scope='Global' AND g.resourceid='00000000-0000-0000-0000-000000000000')
                      OR (g.scope=workload AND g.resourceid=owner_id))
           ),
           jsonb_build_object('id',b.id,'name',b.name,'secret',b.secretid,
               'delivery',b.secretdeliverymode,'target',b.targetpath,
               'variable',CASE WHEN b.kind='Variable' THEN encode(sha256(convert_to(b.value,'UTF8')),'hex') END,
               'rotation',extract(epoch FROM i.updatedat))
           || CASE WHEN d.providertype='VaultCompatibleKvV2' THEN
               jsonb_build_object('vault',encode(sha256(convert_to(jsonb_build_array(
                   d.credentialid,
                   p.destination,p.mountpath,
                   regexp_replace(btrim(d.externalpath,'/'), '/+', '/', 'g'),
                   d.externalkey, d.externalversion
               )::text,'UTF8')),'hex'))
           ELSE '{}'::jsonb END
    FROM winners b
    LEFT JOIN secretdefinitions d ON d.id=b.secretid
    LEFT JOIN internalsecretvalues i ON i.secretid=b.secretid
    LEFT JOIN credentials p ON p.id=d.credentialid
    ORDER BY lower(b.name)
$$;

DROP TABLE secretproviders;

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions)
VALUES ('4c64f607-ab83-478b-b740-2ab141ebad26', 1, 11, '30000000-0000-0000-0000-000000000002', 0);

INSERT INTO permissions (id, permissionlevel, resourcetype, roleid, specificpermissions)
VALUES ('b92f9d9b-a4eb-44e3-9f04-cfdfe33a3ea2', 1, 11, '30000000-0000-0000-0000-000000000003', 0);

-- Initialized under the Core lease before serving MFA requests. The random
-- recovery seed is encrypted with the active field key and survives rotation.
ALTER TABLE instancesetupstates ADD COLUMN protectedrecoveryseed text;

-- Resealing a webhook changes its envelope, never Git inputs or build IDs.
CREATE OR REPLACE TRIGGER stack_release_git_check_inputs
BEFORE UPDATE OF spec, source ON stackreleases FOR EACH ROW
WHEN ((OLD.spec #- '{Webhook,Secret}') IS DISTINCT FROM (NEW.spec #- '{Webhook,Secret}')
      OR OLD.source::jsonb IS DISTINCT FROM NEW.source::jsonb)
EXECUTE FUNCTION advance_stack_git_check_revision();

CREATE OR REPLACE TRIGGER stack_release_build_references
AFTER INSERT OR DELETE ON stackreleases FOR EACH ROW
EXECUTE FUNCTION record_build_spec_ids();

CREATE TRIGGER stack_release_build_references_changed
AFTER UPDATE OF spec, id ON stackreleases FOR EACH ROW
WHEN (OLD.id IS DISTINCT FROM NEW.id OR
      (OLD.spec #- '{Webhook,Secret}') IS DISTINCT FROM (NEW.spec #- '{Webhook,Secret}'))
EXECUTE FUNCTION record_build_spec_ids();

-- Only public identity material. Keep revoked entries across process restarts.
CREATE TABLE directagentenrollments (
    targetkind text NOT NULL CHECK (targetkind IN ('Platform','BuildAgentPool')),
    targetid uuid NOT NULL,
    policy text NOT NULL CHECK (policy IN ('Signed','Bound','Revoked')),
    publickey text,
    managedbyfile boolean NOT NULL DEFAULT false,
    revision bigint NOT NULL CHECK (revision > 0),
    changedat timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (targetkind, targetid),
    CHECK ((policy = 'Bound') = (publickey IS NOT NULL)),
    CHECK (NOT managedbyfile OR policy <> 'Signed')
);

-- A remote definition must never have a second, local source of values.
DO $$
BEGIN
    IF EXISTS (SELECT FROM internalsecretvalues i JOIN secretdefinitions d ON d.id=i.secretid
               WHERE d.providertype <> 'InternalEncrypted') THEN
        RAISE EXCEPTION 'External secrets with local values detected. Reconcile the conflicting definitions and reattach their consumers on the previous build before upgrading.';
    END IF;
END $$;

ALTER TABLE credentials DROP CONSTRAINT credential_method,
    ADD COLUMN providerproject text,
    ADD COLUMN providerenvironment text,
    ADD COLUMN providerconfig text,
    ADD CONSTRAINT credential_method CHECK (
        (usage='Git' AND method IN ('Basic','Token','SshKey')) OR
        (usage='Registry' AND method IN ('DockerHub','GitHub','Custom')) OR
        (usage='SecretProvider' AND method IN ('VaultKvV2','Infisical','Doppler'))),
    ADD CONSTRAINT credential_provider_scope CHECK (
        CASE method
        WHEN 'Infisical' THEN destination LIKE 'https://_%'
            AND nullif(btrim(providerproject),'') IS NOT NULL
            AND nullif(btrim(providerenvironment),'') IS NOT NULL AND providerconfig IS NULL
        WHEN 'Doppler' THEN destination='https://api.doppler.com'
            AND nullif(btrim(providerproject),'') IS NOT NULL
            AND nullif(btrim(providerconfig),'') IS NOT NULL AND providerenvironment IS NULL
        ELSE providerproject IS NULL AND providerenvironment IS NULL AND providerconfig IS NULL END);

ALTER TABLE secretdefinitions DROP CONSTRAINT fk_secret_credential,
    DROP CONSTRAINT definition_source, DROP COLUMN credentialmethod;
ALTER TABLE secretdefinitions
    ADD COLUMN credentialmethod text GENERATED ALWAYS AS
        (CASE providertype WHEN 'VaultCompatibleKvV2' THEN 'VaultKvV2'
            WHEN 'Infisical' THEN 'Infisical' WHEN 'Doppler' THEN 'Doppler' END) STORED,
    ADD CONSTRAINT fk_secret_credential FOREIGN KEY(credentialid,credentialmethod)
        REFERENCES credentials(id,method) ON DELETE RESTRICT,
    ADD CONSTRAINT definition_source CHECK (
        (providertype='InternalEncrypted' AND credentialid IS NULL AND externalpath IS NULL
            AND externalkey IS NULL AND externalversion IS NULL) OR
        (credentialmethod IS NOT NULL AND credentialid IS NOT NULL
            AND nullif(externalkey,'') IS NOT NULL AND
            CASE providertype
            WHEN 'VaultCompatibleKvV2' THEN nullif(externalpath,'') IS NOT NULL
                AND (externalversion IS NULL OR externalversion>0)
            WHEN 'Infisical' THEN externalpath IS NOT NULL AND externalpath LIKE '/%'
                AND externalversion IS NULL
            WHEN 'Doppler' THEN externalpath IS NULL AND externalversion IS NULL
            ELSE false END)),
    ADD CONSTRAINT secret_id_provider UNIQUE (id,providertype);

ALTER TABLE internalsecretvalues DROP CONSTRAINT fk_internalsecretvalues_secretdefinitions_secretid,
    ADD COLUMN internalprovider text GENERATED ALWAYS AS ('InternalEncrypted'::text) STORED,
    ADD CONSTRAINT fk_internalsecretvalues_secretdefinitions_secretid
        FOREIGN KEY(secretid,internalprovider) REFERENCES secretdefinitions(id,providertype) ON DELETE CASCADE;

CREATE OR REPLACE FUNCTION workload_binding_sources(workload text, owner_id uuid, keys text[]) RETURNS TABLE(id uuid, name text, kind text, scope text, value text, secretid uuid, secretdeliverymode text, targetpath text, allowed boolean, revision jsonb)
    LANGUAGE sql STABLE
    AS $$
    -- Keep the keyed global lookup indexable even with a generic plan. Only discovery
    -- passes NULL keys. Choose the winner before checking grants or reading metadata.
    WITH candidates AS (
        SELECT * FROM resourcebindings WHERE scope=workload AND resourceid=owner_id
          AND (keys IS NULL OR lower(name)=ANY(keys))
        UNION ALL
        SELECT * FROM resourcebindings WHERE scope='Global' AND resourceid IS NULL
          AND lower(name)=ANY(keys)
        UNION ALL
        SELECT * FROM resourcebindings WHERE scope='Global' AND resourceid IS NULL AND keys IS NULL
    ), winners AS (
        SELECT DISTINCT ON (lower(name)) * FROM candidates
        ORDER BY lower(name), (scope='Global'), createdat DESC, id DESC
    )
    SELECT b.id,b.name,b.kind,b.scope,b.value,b.secretid,b.secretdeliverymode,b.targetpath,
           b.secretid IS NULL OR EXISTS (
               SELECT 1 FROM secretusegrants g WHERE g.secretid=b.secretid
                 AND ((g.scope='Global' AND g.resourceid='00000000-0000-0000-0000-000000000000')
                      OR (g.scope=workload AND g.resourceid=owner_id))
           ),
           jsonb_build_object('id',b.id,'name',b.name,'secret',b.secretid,
               'delivery',b.secretdeliverymode,'target',b.targetpath,
               'variable',CASE WHEN b.kind='Variable' THEN encode(sha256(convert_to(b.value,'UTF8')),'hex') END,
               'rotation',extract(epoch FROM i.updatedat))
           || CASE WHEN d.providertype='VaultCompatibleKvV2' THEN
               jsonb_build_object('vault',encode(sha256(convert_to(jsonb_build_array(
                   d.credentialid,
                   p.destination,p.mountpath,
                   regexp_replace(btrim(d.externalpath,'/'), '/+', '/', 'g'),
                   d.externalkey, d.externalversion
               )::text,'UTF8')),'hex'))
           WHEN d.providertype IN ('Infisical','Doppler') THEN
               jsonb_build_object('remote',encode(sha256(convert_to(jsonb_build_array(
                   d.providertype,d.credentialid,p.destination,p.providerproject,
                   p.providerenvironment,p.providerconfig,d.externalpath,d.externalkey
               )::text,'UTF8')),'hex'))
           ELSE '{}'::jsonb END
    FROM winners b
    LEFT JOIN secretdefinitions d ON d.id=b.secretid
    LEFT JOIN internalsecretvalues i ON i.secretid=b.secretid
    LEFT JOIN credentials p ON p.id=d.credentialid
    ORDER BY lower(b.name)
$$;

-- A Host project can be visible through multiple Platform connections.
-- The release spec holds the content revision. Disk observations must not change it.
CREATE TABLE stackhostsources (
    stackid uuid PRIMARY KEY REFERENCES stacks(id) ON DELETE CASCADE,
    daemonid text NOT NULL,
    project text NOT NULL,
    initialrevision text NOT NULL,
    problem text,
    changedfiles text[] NOT NULL DEFAULT '{}',
    UNIQUE (daemonid, project)
);

-- A reviewed workload is observable before Core has applied it. Keep this
-- evidence separate from deployment history and discard it after full Apply.
ALTER TABLE stacks ADD COLUMN importreference jsonb;
ALTER TABLE deployments ADD COLUMN adoptedcontainerid text, ADD COLUMN adoptedname text;
ALTER TABLE swarmservices ADD COLUMN adopteddesiredspechash text;

-- Do not duplicate Compose text, credentials or private attachments. Selecting
-- a registry for monitoring alone does not change the imported containers.
CREATE FUNCTION stack_import_definition(spec jsonb) RETURNS text
    LANGUAGE sql STABLE STRICT AS $$
    SELECT encode(sha256(convert_to((spec - '{UpdateBehavior,Webhook,WatchPaths,RegistryId}'::text[])::text,'UTF8')), 'hex')
$$;

-- A repository, branch, Compose path or pin change invalidates the comparison.
CREATE FUNCTION stack_import_git_matches(ref jsonb, spec jsonb) RETURNS boolean
    LANGUAGE sql IMMUTABLE STRICT AS $$
    SELECT COALESCE(ref->'git'->>'gitRepositoryId'=spec->>'GitRepoId'
        AND ref->'git'->>'branch'=spec->>'Branch'
        AND ref->'git'->'composePaths'=spec->'ComposePaths'
        AND ref->'git'->>'requestedCommitSha' IS NOT DISTINCT FROM spec->>'CommitSha'
        AND ref->'git'->>'resolvedCommitSha'<>'',false)
$$;

-- Older imports retained the reviewed IDs but not the reviewed Git SHA.
-- Never infer an installed revision from the current branch head.
UPDATE stacks s SET importreference=jsonb_build_object(
    'project',n.namespace,'swarm',cardinality(n.importedservices)>0,
    'definition',stack_import_definition(r.spec),
    'services',CASE WHEN cardinality(n.importedservices)>0 THEN ARRAY(
        SELECT substring(p.name from length(n.namespace)+2) FROM swarmserviceprojections p
        WHERE p.platformid=n.platformid AND p.stackid=n.stackid AND p.dockerstacknamespace=n.namespace
          AND p.dockerserviceid=ANY(n.importedservices) AND starts_with(p.name,n.namespace || '_')
        ORDER BY 1)
    ELSE ARRAY(SELECT DISTINCT c.composeservicename FROM containers c
        WHERE c.platformid=n.platformid AND c.stackid=n.stackid AND c.stack=n.namespace
          AND c.dockercontainerid=ANY(n.importedcontainers) AND c.composeservicename<>''
        ORDER BY 1) END)
FROM stackreleases r JOIN stackswarmnamespacereservations n
  ON n.stackid=r.stackid AND n.platformid=r.platformid AND n.namespace=r.spec->>'ProjectName'
WHERE r.id=s.currentstackreleaseid AND s.lastappliedspec IS NULL
  AND (cardinality(n.importedcontainers)>0 OR cardinality(n.importedservices)>0);

WITH adopted AS (
    SELECT DISTINCT ON (resourceid) resourceid, info::jsonb AS data, resourcename
    FROM activityevents WHERE eventtype='DeploymentAdopted' AND info IS JSON OBJECT
    ORDER BY resourceid,createdat DESC,id DESC
)
UPDATE deployments d SET adoptedcontainerid=a.data->>'ContainerId', adoptedname=a.resourcename
FROM adopted a WHERE d.id=a.resourceid AND a.data->>'ContainerId'<>''
  AND NOT EXISTS (SELECT FROM activityevents e WHERE e.resourceid=d.id
      AND e.eventtype='DeploymentApplied' AND e.status IN ('Success','Warning'));

-- Activity retention may have removed the event. Only recover a single
-- unlabelled, still linked container with no evidence of a subsequent Apply.
WITH linked AS (
    SELECT deploymentid, min(dockercontainerid) AS dockerid FROM containers
    WHERE deploymentid IS NOT NULL GROUP BY deploymentid
    HAVING count(*)=1 AND NOT bool_or(hascitadelownershiplabels)
)
UPDATE deployments d SET adoptedcontainerid=c.dockerid, adoptedname=d.name
FROM linked c WHERE c.deploymentid=d.id AND d.adoptedcontainerid IS NULL
  AND d.lastappliedspec IS NOT NULL AND d.lastappliedbindings IS NULL
  AND NOT EXISTS (SELECT FROM activityevents e WHERE e.resourceid=d.id
      AND e.eventtype='DeploymentApplied' AND e.status IN ('Success','Warning'));

UPDATE swarmservices SET adopteddesiredspechash=desiredspechash
WHERE lastappliedspec IS NULL AND dockerserviceid IS NOT NULL AND lastappliedruntimehash IS NOT NULL
  AND rowversion=0 AND lastapplieddesiredspechash IS NULL;

CREATE FUNCTION adopted_container_linked(d deployments) RETURNS boolean
    LANGUAGE sql STABLE AS $$
    -- Use the same current container as the Deployment read model.
    SELECT COALESCE((SELECT c.dockercontainerid=d.adoptedcontainerid
        AND c.dockerimageid<>'' AND c.projectionstalesince IS NULL
        FROM containers c WHERE c.deploymentid=d.id AND c.platformid=d.platformid
        ORDER BY c.updated DESC,c.id DESC LIMIT 1),false)
$$;

CREATE FUNCTION service_monitor_digest(s swarmservices) RETURNS text
    LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN s.lastappliedspec IS NOT NULL OR s.dockerserviceid IS NULL OR s.lastappliedruntimehash IS NULL THEN s.appliedimagedigest
        -- Reject digest-only pins, unknown registries and changed tags before
        -- scheduling. The check also validates the fully qualified repository.
        ELSE (SELECT substring(p.image from '@(sha256:[0-9a-f]{64})$')
              FROM swarmserviceprojections p JOIN registries r
              ON r.id=CASE WHEN pg_input_is_valid(s.spec#>>'{Image,RegistryId}', 'uuid')
                    THEN (s.spec#>>'{Image,RegistryId}')::uuid END AND r.status<>'Disabled'
              WHERE p.platformid=s.platformid
                AND p.dockerserviceid=s.dockerserviceid AND p.swarmserviceid=s.id
                AND p.ownership='CitadelService' AND NOT p.isstale
                AND s.spec#>>'{Image,ImageTag}' NOT LIKE '%@%'
                AND substring(p.image from '([^/:@]+:[^/:@]+)@sha256:') =
                    split_part(s.spec#>>'{Image,ImageTag}','/',-1) ||
                    CASE WHEN s.spec#>>'{Image,ImageTag}' ~ ':[^/]+$' THEN '' ELSE ':latest' END
                AND p.liveruntimehash=s.lastappliedruntimehash AND s.lastappliedruntimehash<>'') END
$$;

-- Optional display metadata belongs to the last guarded workload image check.
ALTER TABLE deployments ADD COLUMN autoupdatestate_imagedetails jsonb;
ALTER TABLE swarmservices ADD COLUMN autoupdatestate_imagedetails jsonb;

-- SOPS identities are bound to a Stack source and cannot act as scalar providers.
ALTER TABLE credentials DROP CONSTRAINT credential_method,
    ADD CONSTRAINT credential_method CHECK (
        (usage='Git' AND method IN ('Basic','Token','SshKey')) OR
        (usage='Registry' AND method IN ('DockerHub','GitHub','Custom')) OR
        (usage='SecretProvider' AND method IN ('VaultKvV2','Infisical','Doppler')) OR
        (usage='Sops' AND method='SopsAge'));

-- Remember files created through the linked Stack editor without changing
-- its deployed snapshot. File contents stay on the host and in encrypted history.
ALTER TABLE stackhostsources ADD COLUMN editorfiles jsonb NOT NULL DEFAULT '{}'
    CHECK (jsonb_typeof(editorfiles) = 'object'
       AND jsonb_array_length(jsonb_path_query_array(editorfiles, '$.*')) <= 64);

-- Keep the administrator's choice separate from the current availability.
ALTER TABLE platforms
    ADD COLUMN availability jsonb NOT NULL DEFAULT '{"enabled":true,"windows":[]}',
    ADD COLUMN nexttransition timestamptz;
CREATE INDEX ix_platforms_nexttransition ON platforms (nexttransition)
    WHERE nexttransition IS NOT NULL;

-- Only streaming operations without a native run history need receipts.
CREATE TABLE operationreceipts (
    id text PRIMARY KEY,
    actorid uuid NOT NULL,
    kind text NOT NULL CHECK (kind IN ('Deployment', 'Stack', 'Rollback', 'Pull')),
    targetid uuid NOT NULL,
    platformid uuid NOT NULL,
    name text NOT NULL,
    claimversion bigint,
    releaseid uuid,
    activityid uuid,
    status text NOT NULL DEFAULT 'Running' CHECK (status IN ('Running', 'Succeeded', 'Failed', 'Warning', 'Unconfirmed')),
    startedat timestamptz NOT NULL DEFAULT clock_timestamp(),
    finishedat timestamptz
);
CREATE INDEX ix_operationreceipts_started ON operationreceipts (startedat);

CREATE UNIQUE INDEX ix_operationreceipts_stack_claim ON operationreceipts (targetid, claimversion)
    WHERE kind IN ('Stack', 'Rollback') AND finishedat IS NULL;

CREATE TABLE operationlogs (
    operationid text NOT NULL REFERENCES operationreceipts(id) ON DELETE CASCADE,
    sequence integer NOT NULL CHECK (sequence > 0),
    createdat timestamptz NOT NULL,
    stage text,
    severity text NOT NULL CHECK (severity IN ('info','warning','error','success')),
    message text NOT NULL CHECK (octet_length(message) <= 4096),
    PRIMARY KEY (operationid, sequence)
);
CREATE INDEX ix_operationlogs_retention ON operationlogs (createdat);

ALTER TABLE operationlogs
    ADD COLUMN kind text NOT NULL DEFAULT 'output' CHECK (kind IN ('output','policy','terminal')),
    ADD COLUMN truncated boolean NOT NULL DEFAULT false;

-- Manual runs of the built-in Back up and deploy workflow. Each child
-- association is written inside the native admission transaction.
CREATE TABLE workflowruns (
    id uuid PRIMARY KEY,
    actorid uuid NOT NULL,
    stackid uuid NOT NULL,
    policyid uuid NOT NULL,
    channelid uuid NOT NULL,
    stackversion bigint NOT NULL,
    policyversion bigint NOT NULL,
    channelversion text NOT NULL,
    stage text NOT NULL CHECK (stage IN ('Backup','Deploy','Health','Notify','Delivering')),
    status text NOT NULL DEFAULT 'Running' CHECK (status IN ('Running','Succeeded','Failed','Cancelled','Unconfirmed')),
    cancelrequested boolean NOT NULL DEFAULT false,
    backuprunid uuid UNIQUE,
    operationid text UNIQUE,
    releaseid uuid,
    snapshots text[] NOT NULL DEFAULT '{}',
    deployedcontainers text[] NOT NULL DEFAULT '{}',
    failedstep text,
    reason text,
    delivery text,
    healthafter timestamptz,
    healthyat timestamptz,
    startedat timestamptz NOT NULL DEFAULT clock_timestamp(),
    finishedat timestamptz,
    nextcheck timestamptz NOT NULL DEFAULT clock_timestamp(),
    rowversion bigint NOT NULL DEFAULT 0,
    CHECK ((status = 'Running') = (finishedat IS NULL)),
    CHECK (operationid IS NULL OR (backuprunid IS NOT NULL AND cardinality(snapshots)>0))
);
CREATE UNIQUE INDEX ix_workflowruns_active ON workflowruns(stackid) WHERE finishedat IS NULL;
CREATE INDEX ix_workflowruns_due ON workflowruns(nextcheck,id) WHERE finishedat IS NULL;
CREATE INDEX ix_workflowruns_actor ON workflowruns(actorid,startedat DESC);

-- Keep historical channel and delivery evidence. New runs select rules independently.
ALTER TABLE workflowruns
    ALTER COLUMN channelid DROP NOT NULL,
    ALTER COLUMN channelversion DROP NOT NULL,
    ADD COLUMN successruleid uuid,
    ADD COLUMN failureruleid uuid,
    ADD COLUMN cancellationruleid uuid,
    ADD COLUMN unconfirmedruleid uuid,
    ADD COLUMN alerteventid uuid,
    ADD COLUMN alertstatus text CHECK (alertstatus IN ('Pending','Created','Suppressed','Failed'));
CREATE INDEX ix_workflowruns_pending_alert ON workflowruns(nextcheck,id) WHERE alertstatus='Pending';

-- Never replay a direct send whose outcome was not recorded before upgrading.
UPDATE workflowruns SET
    status=CASE WHEN failedstep IS NOT NULL THEN 'Failed'
                WHEN stage='Delivering' THEN 'Unconfirmed'
                WHEN cancelrequested THEN 'Cancelled' ELSE 'Succeeded' END,
    delivery=CASE WHEN stage='Delivering' THEN 'Unknown' ELSE 'Skipped' END,
    reason=COALESCE(reason,CASE WHEN stage='Delivering' THEN 'Prior notification outcome unknown. Check the original destination.' ELSE 'Direct notification skipped during upgrade.' END),
    finishedat=clock_timestamp(),rowversion=rowversion+1
WHERE finishedat IS NULL AND stage IN ('Notify','Delivering');

INSERT INTO alertrules(id,createdbyactorid,limitedto,quiethours,name,type,severity,status) VALUES
('019d0000-0001-7000-8002-000000000001','00000000-0000-0000-0000-000000000001','[]','[]','Workflow Succeeded','WorkflowSucceeded','Info','Enabled'),
('019d0000-0001-7000-8002-000000000002','00000000-0000-0000-0000-000000000001','[]','[]','Workflow Failed','WorkflowFailed','Critical','Enabled'),
('019d0000-0001-7000-8002-000000000003','00000000-0000-0000-0000-000000000001','[]','[]','Workflow Cancelled','WorkflowCancelled','Info','Enabled'),
('019d0000-0001-7000-8002-000000000004','00000000-0000-0000-0000-000000000001','[]','[]','Workflow Unconfirmed','WorkflowUnconfirmed','Warning','Enabled');

-- A channel selected before rule-based alerts has no equivalent authorized rule.
-- Keep that fact visible through subsequent backup, deployment and health transitions.
ALTER TABLE workflowruns DROP CONSTRAINT workflowruns_alertstatus_check,
    ADD CONSTRAINT workflowruns_alertstatus_check
        CHECK (alertstatus IN ('Pending','Created','Suppressed','Failed','SkippedOnUpgrade'));

UPDATE workflowruns SET alertstatus='SkippedOnUpgrade', delivery='Skipped', rowversion=rowversion+1
WHERE channelid IS NOT NULL AND delivery IS NULL AND alertstatus IS NULL
  AND stage IN ('Backup','Deploy','Health') AND status <> 'Cancelled';

-- A deleted custom rule removes its events. Retain the outcome and creation evidence.
UPDATE workflowruns w SET alerteventid=NULL
WHERE alerteventid IS NOT NULL AND NOT EXISTS (SELECT FROM alertevents e WHERE e.id=w.alerteventid);
CREATE INDEX ix_workflowruns_alertevent ON workflowruns(alerteventid) WHERE alerteventid IS NOT NULL;
ALTER TABLE workflowruns ADD CONSTRAINT fk_workflowruns_alertevent
    FOREIGN KEY (alerteventid) REFERENCES alertevents(id) ON DELETE SET NULL;

CREATE TABLE workflowdefinitions (
    id uuid PRIMARY KEY,
    actorid uuid NOT NULL REFERENCES actors(id) ON DELETE CASCADE,
    rowversion bigint NOT NULL CHECK (rowversion > 0),
    definition jsonb NOT NULL,
    CHECK ((definition->>'id')::uuid=id AND (definition->>'version')::bigint=rowversion)
);
CREATE INDEX ix_workflowdefinitions_actor ON workflowdefinitions(actorid);

-- Runs retain their own execution plan even after edits or deletion.
ALTER TABLE workflowruns DROP CONSTRAINT workflowruns_stage_check,
    ADD CONSTRAINT workflowruns_stage_check CHECK (stage IN ('Backup','Deploy','Health','Notify','Delivering','Delay','Script','Deployment')),
    ADD COLUMN plan jsonb,
    ADD COLUMN nodeindex integer NOT NULL DEFAULT 0 CHECK (nodeindex BETWEEN 0 AND 31),
    ADD COLUMN children jsonb NOT NULL DEFAULT '{}',
    ADD COLUMN resumeat timestamptz;

-- A saved Script or Deployment path has no Stack reservation.
ALTER TABLE workflowruns
    ALTER COLUMN stackid DROP NOT NULL,
    ALTER COLUMN policyid DROP NOT NULL,
    ADD CONSTRAINT workflowruns_targets_check CHECK (
        (stackid IS NOT NULL AND policyid IS NOT NULL)
        OR (stackid IS NULL AND policyid IS NULL AND plan IS NOT NULL
            AND stackversion=0 AND policyversion=0
            AND stage IN ('Script','Deployment','Delay'))
    );
CREATE UNIQUE INDEX ix_workflowruns_active_definition
    ON workflowruns ((plan->'definition'->>'id'))
    WHERE finishedat IS NULL AND stackid IS NULL;

-- A schedule watermark advances with the queue write. At most one occurrence
-- waits per workflow. Only the matching revision may consume its request key.
ALTER TABLE workflowdefinitions ADD COLUMN lastscheduledrunat timestamptz;
CREATE TABLE workflowpending (
    definitionid uuid PRIMARY KEY REFERENCES workflowdefinitions(id) ON DELETE CASCADE,
    revision bigint NOT NULL,
    requestid uuid NOT NULL UNIQUE DEFAULT uuidv7(),
    queuedat timestamptz NOT NULL DEFAULT clock_timestamp(),
    sourcerunid uuid,
    scheduledminute timestamptz,
    CHECK (num_nonnulls(sourcerunid,scheduledminute)=1)
);
CREATE INDEX ix_workflowpending_queue ON workflowpending(queuedat,requestid);
CREATE INDEX ix_workflowdefinitions_event ON workflowdefinitions
    ((definition->'event'->>'scriptId'), (definition->'event'->>'outcome'))
    WHERE definition ? 'event';

CREATE FUNCTION workflow_trigger_edited() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP='UPDATE' THEN
        DELETE FROM workflowpending WHERE definitionid=NEW.id;
    END IF;
    IF NEW.definition ? 'schedule' OR OLD.definition ? 'schedule' THEN
        -- Saving an edit must not cause a deployment in the current minute.
        NEW.lastscheduledrunat := greatest(NEW.lastscheduledrunat,date_trunc('minute',clock_timestamp()));
        PERFORM pg_notify('citadel_schedules','Workflow:'||NEW.id::text);
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER workflow_trigger_edited BEFORE INSERT OR UPDATE OF definition ON workflowdefinitions
    FOR EACH ROW EXECUTE FUNCTION workflow_trigger_edited();
CREATE TRIGGER workflow_schedule_removed AFTER DELETE ON workflowdefinitions
    FOR EACH ROW EXECUTE FUNCTION notify_resource_schedule('Workflow','key');

-- Capture terminal transitions in the Script settlement transaction, including
-- recovery. Workflow children must never recursively trigger another workflow.
CREATE FUNCTION workflow_script_finished() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO workflowpending(definitionid,revision,sourcerunid)
    SELECT d.id,d.rowversion,NEW.id FROM workflowdefinitions d
    WHERE d.definition ? 'event' AND COALESCE((d.definition->>'enabled')::boolean,true)
      AND d.definition->'event'->>'scriptId'=NEW.scriptid::text
      AND d.definition->'event'->>'outcome'=NEW.status
      AND NOT EXISTS (SELECT FROM workflowruns r WHERE r.finishedat IS NULL AND r.plan->'definition'->>'id'=d.id::text)
    -- Recheck after a concurrent edit and avoid queuing a deleted revision.
    ORDER BY d.id FOR SHARE OF d
    ON CONFLICT DO NOTHING;
    IF FOUND THEN
        PERFORM pg_notify('citadel_workflow_work','');
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER workflow_script_finished AFTER UPDATE OF status ON scriptruns
    FOR EACH ROW WHEN (NEW.trigger <> 'Workflow' AND OLD.status IN ('Queued','Running') AND NEW.status IN ('Succeeded','Failed'))
    EXECUTE FUNCTION workflow_script_finished();

-- Keep pending trigger identity across changes that cannot affect execution.
CREATE OR REPLACE FUNCTION workflow_trigger_edited() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    metadata text[] := ARRAY['name','description','version','positions'];
BEGIN
    IF TG_OP='UPDATE' THEN
        IF (OLD.definition - metadata) = (NEW.definition - metadata) THEN
            UPDATE workflowpending SET revision=NEW.rowversion
            WHERE definitionid=NEW.id AND revision=OLD.rowversion;
            RETURN NEW;
        END IF;
        DELETE FROM workflowpending WHERE definitionid=NEW.id;
    END IF;
    IF NEW.definition ? 'schedule' OR OLD.definition ? 'schedule' THEN
        NEW.lastscheduledrunat := greatest(NEW.lastscheduledrunat,date_trunc('minute',clock_timestamp()));
        PERFORM pg_notify('citadel_schedules','Workflow:'||NEW.id::text);
    END IF;
    RETURN NEW;
END $$;

-- Execution uncertainty survives a later acknowledgement of remote cleanup.
ALTER TABLE scriptruns ADD COLUMN outcomeuncertain boolean NOT NULL DEFAULT false;
UPDATE scriptruns r SET outcomeuncertain=true
WHERE r.status NOT IN ('Queued','Running') AND (
    r.errormessage='Script run was interrupted by a Core restart.'
    OR EXISTS (SELECT FROM scriptexecutorreservations WHERE runid=r.id AND NOT cleanupconfirmed)
);

CREATE OR REPLACE TRIGGER workflow_script_finished AFTER UPDATE OF status ON scriptruns
    FOR EACH ROW WHEN (NOT NEW.outcomeuncertain AND NEW.trigger <> 'Workflow'
        AND OLD.status IN ('Queued','Running') AND NEW.status IN ('Succeeded','Failed'))
    EXECUTE FUNCTION workflow_script_finished();

CREATE INDEX ix_workflowruns_definition_history ON workflowruns
    (actorid, (plan->'definition'->>'id'), startedat DESC, id DESC)
    WHERE plan IS NOT NULL;

-- Keep the original Stack version for request replay and deployment admission.
-- Until an image check advances this value, use the committed Apply version.
ALTER TABLE workflowruns ADD COLUMN healthstackversion bigint;

-- A protected Stack sequence still requires its backup evidence. Independent
-- state operations use their own targets and cannot satisfy an Apply guard.
ALTER TABLE workflowruns DROP CONSTRAINT workflowruns_stage_check,
    ADD CONSTRAINT workflowruns_stage_check CHECK (stage IN ('Backup','Deploy','Health','Notify','Delivering','Delay','Script','Deployment','StackAction')),
    DROP CONSTRAINT workflowruns_targets_check,
    ADD CONSTRAINT workflowruns_targets_check CHECK (
        (stackid IS NOT NULL AND policyid IS NOT NULL)
        OR (stackid IS NULL AND policyid IS NULL AND plan IS NOT NULL
            AND stackversion=0 AND policyversion=0
            AND stage IN ('Script','Deployment','Delay','StackAction'))
    );

-- Exact reverse lookup for native completions. A state mutation has no native
-- run table, so its completion receipt lives with its workflow claim.
CREATE TABLE workflowstepclaims (
    runid uuid NOT NULL REFERENCES workflowruns(id) ON DELETE CASCADE,
    nodeindex integer NOT NULL CHECK (nodeindex BETWEEN 0 AND 31),
    kind text NOT NULL,
    operationid text NOT NULL,
    targetid uuid NOT NULL,
    revision bigint NOT NULL,
    outcome text CHECK (outcome IN ('Succeeded','Failed','Unconfirmed')),
    finishedat timestamptz,
    PRIMARY KEY (runid,nodeindex),
    UNIQUE (kind,operationid),
    CHECK ((outcome IS NULL) = (finishedat IS NULL))
);
INSERT INTO workflowstepclaims(runid,nodeindex,kind,operationid,targetid,revision)
SELECT w.id,child.key::int,node->>'kind',child.value,
       (node->>(lower(node->>'kind')||'Id'))::uuid,
       (w.plan->'revisions'->>child.key)::bigint
FROM workflowruns w CROSS JOIN LATERAL jsonb_each_text(w.children) child
CROSS JOIN LATERAL (SELECT w.plan->'definition'->'nodes'->(child.key::int) AS node) n
WHERE node->>'kind' IN ('Script','Deployment');

-- A definition can change or be deleted while its earlier runs remain visible.
-- Each owner has its own references. A target going away must not erase the
-- evidence used for authorization, so only the owning row has a foreign key.
CREATE TABLE workflowdefinitionreferences (
    definitionid uuid NOT NULL REFERENCES workflowdefinitions(id) ON DELETE CASCADE,
    resourcetype integer NOT NULL,
    resourceid uuid NOT NULL,
    PRIMARY KEY (definitionid, resourcetype, resourceid)
);
CREATE TABLE workflowrunreferences (
    runid uuid NOT NULL REFERENCES workflowruns(id) ON DELETE CASCADE,
    resourcetype integer NOT NULL,
    resourceid uuid NOT NULL,
    activestack boolean NOT NULL CHECK (NOT activestack OR resourcetype=2),
    PRIMARY KEY (runid, resourcetype, resourceid)
);

-- ResourceType IDs are the same ones stored by resourceaccesses and permissions.
-- Repeated steps and a Script used as both trigger and action need one grant.
CREATE FUNCTION workflow_resource_references(doc jsonb, stack_id uuid, policy_id uuid)
RETURNS TABLE(resourcetype integer, resourceid uuid)
LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT DISTINCT kind, id
    FROM (
        VALUES (2, stack_id), (16, policy_id), (13, (doc->'event'->>'scriptId')::uuid)
        UNION ALL
        SELECT CASE node->>'kind' WHEN 'Deployment' THEN 1 WHEN 'StackAction' THEN 2 WHEN 'Script' THEN 13 END,
               CASE node->>'kind' WHEN 'Deployment' THEN (node->>'deploymentId')::uuid
                                  WHEN 'StackAction' THEN (node->>'stackId')::uuid
                                  WHEN 'Script' THEN (node->>'scriptId')::uuid END
        FROM jsonb_array_elements(doc->'nodes') node
    ) refs(kind, id)
    WHERE id IS NOT NULL
$$;

CREATE FUNCTION record_workflow_definition_references() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP='UPDATE' THEN
        DELETE FROM workflowdefinitionreferences WHERE definitionid=NEW.id;
    END IF;
    IF NOT (NEW.definition ? 'deleted') THEN
        INSERT INTO workflowdefinitionreferences
        SELECT NEW.id, ref.* FROM workflow_resource_references(NEW.definition,
            (NEW.definition->'targets'->>'stack')::uuid, (NEW.definition->'targets'->>'policy')::uuid) ref;
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER workflow_definition_references AFTER INSERT OR UPDATE OF definition ON workflowdefinitions
    FOR EACH ROW EXECUTE FUNCTION record_workflow_definition_references();

CREATE FUNCTION record_workflow_run_references() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP='UPDATE' THEN
        DELETE FROM workflowrunreferences WHERE runid=NEW.id;
    END IF;
    INSERT INTO workflowrunreferences
    SELECT NEW.id, ref.*, ref.resourcetype=2 AND NEW.finishedat IS NULL
    FROM workflow_resource_references(NEW.plan->'definition', NEW.stackid, NEW.policyid) ref
    -- Acquire every Stack in the same order across overlapping workflows.
    ORDER BY ref.resourcetype, ref.resourceid;
    RETURN NULL;
END $$;
CREATE TRIGGER workflow_run_references AFTER INSERT ON workflowruns
    FOR EACH ROW EXECUTE FUNCTION record_workflow_run_references();
-- A progress update changes the mutable plan state, not the saved definition.
CREATE TRIGGER workflow_run_references_changed AFTER UPDATE OF plan, stackid, policyid ON workflowruns
    FOR EACH ROW WHEN (OLD.stackid IS DISTINCT FROM NEW.stackid OR OLD.policyid IS DISTINCT FROM NEW.policyid
        OR OLD.plan->'definition' IS DISTINCT FROM NEW.plan->'definition')
    EXECUTE FUNCTION record_workflow_run_references();

-- Keep historical references for access checks. Release the Stack reservations
-- in the same transaction that records the terminal status.
CREATE FUNCTION settle_workflow_stack_reservations() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE workflowrunreferences SET activestack=(NEW.finishedat IS NULL)
    WHERE runid=NEW.id AND resourcetype=2 AND activestack IS DISTINCT FROM (NEW.finishedat IS NULL);
    RETURN NULL;
END $$;
CREATE TRIGGER workflow_run_reservations AFTER UPDATE OF finishedat ON workflowruns
    FOR EACH ROW WHEN ((OLD.finishedat IS NULL) <> (NEW.finishedat IS NULL))
    EXECUTE FUNCTION settle_workflow_stack_reservations();

INSERT INTO workflowdefinitionreferences
SELECT d.id, ref.* FROM workflowdefinitions d CROSS JOIN LATERAL
    workflow_resource_references(d.definition,
        (d.definition->'targets'->>'stack')::uuid, (d.definition->'targets'->>'policy')::uuid) ref
WHERE NOT (d.definition ? 'deleted');
INSERT INTO workflowrunreferences
SELECT w.id, ref.*, ref.resourcetype=2 AND w.finishedat IS NULL FROM workflowruns w CROSS JOIN LATERAL
    workflow_resource_references(w.plan->'definition', w.stackid, w.policyid) ref;

CREATE INDEX ix_workflowdefinitionreferences_resource ON workflowdefinitionreferences
    (resourcetype, resourceid, definitionid);
CREATE UNIQUE INDEX ix_workflowrunreferences_active_stack ON workflowrunreferences(resourceid)
    WHERE activestack;

-- Only the most recent unadmitted automatic start is shown for the
-- current configuration. Never retain a native error or source payload.
ALTER TABLE workflowdefinitions
    ADD COLUMN triggerrejectedat timestamptz,
    ADD COLUMN triggerrejection text,
    ADD CONSTRAINT workflowdefinitions_triggerrejection_check CHECK (
        (triggerrejectedat IS NULL) = (triggerrejection IS NULL)
        AND triggerrejection IN ('Access','Unavailable','Changed','Busy','Configuration')
    );

CREATE FUNCTION clear_workflow_trigger_rejection() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.triggerrejectedat := NULL;
    NEW.triggerrejection := NULL;
    RETURN NEW;
END $$;
CREATE TRIGGER clear_workflow_trigger_rejection BEFORE UPDATE OF definition ON workflowdefinitions
    FOR EACH ROW WHEN (OLD.triggerrejectedat IS NOT NULL AND
        (OLD.definition - ARRAY['name','description','version','positions'])
        IS DISTINCT FROM (NEW.definition - ARRAY['name','description','version','positions']))
    EXECUTE FUNCTION clear_workflow_trigger_rejection();

-- A queued Script retains its input/output declarations across definition edits.
ALTER TABLE scripts ADD COLUMN contract jsonb NOT NULL DEFAULT '{}'::jsonb;
ALTER TABLE scriptruns
    ADD COLUMN contract jsonb NOT NULL DEFAULT '{}'::jsonb,
    ADD COLUMN outputs jsonb NOT NULL DEFAULT '{}'::jsonb;

-- Run Build uses its saved Build Project as both an execution and a history permission target.
ALTER TABLE workflowruns DROP CONSTRAINT workflowruns_stage_check,
    ADD CONSTRAINT workflowruns_stage_check CHECK (stage IN ('Backup','Deploy','Health','Notify','Delivering','Delay','Script','Deployment','StackAction','Build')),
    DROP CONSTRAINT workflowruns_targets_check,
    ADD CONSTRAINT workflowruns_targets_check CHECK (
        (stackid IS NOT NULL AND policyid IS NOT NULL)
        OR (stackid IS NULL AND policyid IS NULL AND plan IS NOT NULL
            AND stackversion=0 AND policyversion=0
            AND stage IN ('Script','Deployment','Delay','StackAction','Build'))
    );

CREATE OR REPLACE FUNCTION workflow_resource_references(doc jsonb, stack_id uuid, policy_id uuid)
RETURNS TABLE(resourcetype integer, resourceid uuid)
LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT DISTINCT kind, id
    FROM (
        VALUES (2, stack_id), (16, policy_id), (13, (doc->'event'->>'scriptId')::uuid)
        UNION ALL
        SELECT CASE node->>'kind' WHEN 'Build' THEN 18 WHEN 'Deployment' THEN 1 WHEN 'StackAction' THEN 2 WHEN 'Script' THEN 13 END,
               CASE node->>'kind' WHEN 'Build' THEN (node->>'buildProjectId')::uuid
                                  WHEN 'Deployment' THEN (node->>'deploymentId')::uuid
                                  WHEN 'StackAction' THEN (node->>'stackId')::uuid
                                  WHEN 'Script' THEN (node->>'scriptId')::uuid END
        FROM jsonb_array_elements(doc->'nodes') node
    ) refs(kind, id)
    WHERE id IS NOT NULL
$$;

-- A Git ref is mutable. Keep the result of the exact sync with its workflow claim.
ALTER TABLE workflowstepclaims
    ADD COLUMN gitbranch text,
    ADD COLUMN gitassociationversion bigint,
    ADD COLUMN gitcommitsha text,
    ADD COLUMN gitchanged boolean;
CREATE UNIQUE INDEX ix_workflowstepclaims_git_pending ON workflowstepclaims(targetid)
    WHERE kind='GitSync' AND outcome IS NULL;

ALTER TABLE workflowruns DROP CONSTRAINT workflowruns_stage_check,
    ADD CONSTRAINT workflowruns_stage_check CHECK (stage IN ('Backup','Deploy','Health','Notify','Delivering','Delay','Script','Deployment','StackAction','Build','GitSync')),
    DROP CONSTRAINT workflowruns_targets_check,
    ADD CONSTRAINT workflowruns_targets_check CHECK (
        (stackid IS NOT NULL AND policyid IS NOT NULL)
        OR (stackid IS NULL AND policyid IS NULL AND plan IS NOT NULL
            AND stackversion=0 AND policyversion=0
            AND stage IN ('Script','Deployment','Delay','StackAction','Build','GitSync'))
    );

CREATE OR REPLACE FUNCTION workflow_resource_references(doc jsonb, stack_id uuid, policy_id uuid)
RETURNS TABLE(resourcetype integer, resourceid uuid)
LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT DISTINCT kind, id
    FROM (
        VALUES (2, stack_id), (16, policy_id), (13, (doc->'event'->>'scriptId')::uuid)
        UNION ALL
        SELECT CASE node->>'kind' WHEN 'GitSync' THEN 4 WHEN 'Build' THEN 18 WHEN 'Deployment' THEN 1 WHEN 'StackAction' THEN 2 WHEN 'Script' THEN 13 END,
               CASE node->>'kind' WHEN 'GitSync' THEN (node->>'gitRepositoryId')::uuid
                                  WHEN 'Build' THEN (node->>'buildProjectId')::uuid
                                  WHEN 'Deployment' THEN (node->>'deploymentId')::uuid
                                  WHEN 'StackAction' THEN (node->>'stackId')::uuid
                                  WHEN 'Script' THEN (node->>'scriptId')::uuid END
        FROM jsonb_array_elements(doc->'nodes') node
    ) refs(kind, id)
    WHERE id IS NOT NULL
$$;

ALTER TABLE workflowruns DROP CONSTRAINT workflowruns_stage_check,
    ADD CONSTRAINT workflowruns_stage_check CHECK (stage IN ('Backup','Deploy','Health','Notify','Delivering','Delay','Script','Deployment','StackAction','Build','GitSync','DeploymentAction','ContainerAction')),
    DROP CONSTRAINT workflowruns_targets_check,
    ADD CONSTRAINT workflowruns_targets_check CHECK (
        (stackid IS NOT NULL AND policyid IS NOT NULL)
        OR (stackid IS NULL AND policyid IS NULL AND plan IS NOT NULL
            AND stackversion=0 AND policyversion=0
            AND stage IN ('Script','Deployment','Delay','StackAction','Build','GitSync','DeploymentAction','ContainerAction'))
    );

CREATE OR REPLACE FUNCTION workflow_resource_references(doc jsonb, stack_id uuid, policy_id uuid)
RETURNS TABLE(resourcetype integer, resourceid uuid)
LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT DISTINCT kind, id
    FROM (
        VALUES (2, stack_id), (16, policy_id), (13, (doc->'event'->>'scriptId')::uuid)
        UNION ALL
        SELECT CASE node->>'kind' WHEN 'GitSync' THEN 4 WHEN 'Build' THEN 18 WHEN 'DeploymentAction' THEN 1 WHEN 'ContainerAction' THEN 0 WHEN 'Deployment' THEN 1 WHEN 'StackAction' THEN 2 WHEN 'Script' THEN 13 END,
               CASE node->>'kind' WHEN 'GitSync' THEN (node->>'gitRepositoryId')::uuid
                                  WHEN 'Build' THEN (node->>'buildProjectId')::uuid
                                  WHEN 'ContainerAction' THEN (node->>'platformId')::uuid
                                  WHEN 'DeploymentAction' THEN (node->>'deploymentId')::uuid
                                  WHEN 'Deployment' THEN (node->>'deploymentId')::uuid
                                  WHEN 'StackAction' THEN (node->>'stackId')::uuid
                                  WHEN 'Script' THEN (node->>'scriptId')::uuid END
        FROM jsonb_array_elements(doc->'nodes') node
    ) refs(kind, id)
    WHERE id IS NOT NULL
$$;
