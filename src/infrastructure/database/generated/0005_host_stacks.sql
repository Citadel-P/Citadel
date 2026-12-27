-- The Stack's Created revision holds only its selection. A link is never
-- evidence of a successful deployment or of authority over a Docker ID.
CREATE TABLE hoststacklinks (
    stackid uuid PRIMARY KEY REFERENCES stacks(id) ON DELETE CASCADE,
    generation uuid UNIQUE NOT NULL,
    platformid uuid NOT NULL REFERENCES platforms(id) ON DELETE RESTRICT,
    daemonid text NOT NULL CHECK (daemonid <> ''),
    project text NOT NULL CHECK (project ~ '^[a-z0-9][a-z0-9_-]{0,62}$'),
    treeidentity text NOT NULL CHECK (treeidentity <> ''),
    mappingrevision text NOT NULL,
    sealedbaseline text NOT NULL,
    sourcestate text NOT NULL DEFAULT 'Unchanged'
        CHECK (sourcestate IN ('Unchanged','Changed','Missing','Invalid','AccessDenied','Unavailable')),
    sourcesequence bigint NOT NULL DEFAULT 0,
    lastsuccessfulcheck timestamptz NOT NULL DEFAULT now(),
    nextsourcecheck timestamptz NOT NULL DEFAULT (now() + interval '5 minutes'),
    policyrevision bigint NOT NULL DEFAULT 0,
    grantrevision bigint NOT NULL DEFAULT 0,
    deploymentrevision bigint NOT NULL DEFAULT 0,
    membershiprevision bigint NOT NULL DEFAULT 0,
    scansequence bigint NOT NULL DEFAULT 0,
    confirmedreleaseid uuid REFERENCES stackreleases(id) ON DELETE SET NULL,
    desiredselection jsonb NOT NULL,
    selectionrevision bigint NOT NULL DEFAULT 0 CHECK (selectionrevision >= 0),
    evidencerevision bigint NOT NULL DEFAULT 0 CHECK (evidencerevision >= 0),
    importmapping text NOT NULL,
    sealedgraph text,
    sealedapplied text,
    lastempty timestamptz,
    continuitylost boolean NOT NULL DEFAULT true,
    requiresreview boolean NOT NULL DEFAULT false,
    UNIQUE (generation, stackid),
    UNIQUE (daemonid, project),
    UNIQUE (daemonid, treeidentity),
    UNIQUE (generation, daemonid)
);

CREATE INDEX hoststacklinks_due ON hoststacklinks(nextsourcecheck,stackid);

CREATE TABLE hoststackdecisions (
    generation uuid NOT NULL REFERENCES hoststacklinks(generation) ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('Automatic','Deployment')),
    revision bigint NOT NULL CHECK (revision > 0),
    administratorid uuid NOT NULL,
    approvedat timestamptz NOT NULL DEFAULT now(),
    sealedscope text NOT NULL,
    revokedat timestamptz,
    decisionid uuid NOT NULL UNIQUE DEFAULT uuidv7(),
    pendingactivation boolean NOT NULL DEFAULT false CHECK (NOT pendingactivation OR kind='Automatic'),
    observedcontinuity bytea CHECK(kind='Automatic' AND octet_length(observedcontinuity)=32 OR observedcontinuity IS NULL),
    PRIMARY KEY (generation,kind,revision)
);
CREATE UNIQUE INDEX hoststackdecisions_current ON hoststackdecisions(generation,kind)
    WHERE revokedat IS NULL;

CREATE TABLE hoststackmembers (
    generation uuid NOT NULL,
    daemonid text NOT NULL,
    containerid text NOT NULL CHECK (containerid ~ '^[0-9a-f]{64}$'),
    service text NOT NULL CHECK (service <> ''),
    replica integer NOT NULL CHECK (replica > 0),
    proof text NOT NULL CHECK (proof IN ('Import','Review','Automatic')),
    grantrevision bigint,
    sealedevidence text NOT NULL,
    retiredat timestamptz,
    suspended boolean NOT NULL DEFAULT true,
    memberid uuid NOT NULL UNIQUE DEFAULT uuidv7(),
    interrupted boolean NOT NULL DEFAULT false,
    PRIMARY KEY (generation,containerid),
    FOREIGN KEY (generation,daemonid) REFERENCES hoststacklinks(generation,daemonid) ON DELETE CASCADE,
    CHECK ((proof = 'Automatic') = (grantrevision IS NOT NULL))
);
CREATE UNIQUE INDEX hoststackmembers_active_id ON hoststackmembers(daemonid,containerid)
    WHERE retiredat IS NULL;
CREATE UNIQUE INDEX hoststackmembers_active_slot ON hoststackmembers(generation,service,replica)
    WHERE retiredat IS NULL;

CREATE TABLE hoststackreviews (
    id uuid PRIMARY KEY,
    actorid uuid NOT NULL,
    credentialid uuid NOT NULL,
    platformid uuid NOT NULL REFERENCES platforms(id) ON DELETE CASCADE,
    generation uuid REFERENCES hoststacklinks(generation) ON DELETE CASCADE,
    purpose text NOT NULL CHECK (purpose IN
        ('Link','Import','Relink','Selection','Mapping','DataIdentity','ResolveSave','ResolveAttempt','Members','Automatic','Deployment','Open','Save','Apply','Rollback')),
    issuedat timestamptz NOT NULL DEFAULT now(),
    CHECK (expiresat>issuedat AND expiresat<=issuedat+interval '5 minutes'),
    expiresat timestamptz NOT NULL,
    sealedevidence text NOT NULL,
    CHECK ((generation IS NULL) = (purpose IN ('Link','Import')))
);
CREATE INDEX hoststackreviews_expiry ON hoststackreviews(expiresat);

CREATE TABLE hoststackattempts (
    id uuid PRIMARY KEY,
    generation uuid NOT NULL REFERENCES hoststacklinks(generation) ON DELETE CASCADE,
    operationkey uuid NOT NULL,
    actorid uuid NOT NULL,
    credentialid uuid NOT NULL,
    purpose text NOT NULL CHECK (purpose IN ('Apply','Rollback','Save','State')),
    claimfence uuid NOT NULL,
    grantrevision bigint NOT NULL,
    deploymentrevision bigint NOT NULL,
    membershiprevision bigint NOT NULL,
    sealedevidence text NOT NULL,
    claimedat timestamptz NOT NULL DEFAULT now(),
    dispatchedat timestamptz,
    settledat timestamptz,
    commandoutcome text CHECK (commandoutcome IN ('Succeeded','Failed','Unknown')),
    verification text CHECK (verification IN ('Verified','Partial','Conflict','Unknown')),
    decision text CHECK (decision IN ('Rejected','Confirmed','Unconfirmed','Failed')),
    reason text,
    observedids text[] CHECK (cardinality(observedids)<=512),
    executorboot uuid,
    executor text CHECK(executor IN ('Local','Agent','EdgeAgent')),
    membercursor integer NOT NULL DEFAULT 0 CHECK (membercursor BETWEEN 0 AND 512),
    CHECK (purpose='State' OR membercursor=0),
    CHECK (purpose<>'State' OR decision IS DISTINCT FROM 'Confirmed'),
    planid uuid NOT NULL UNIQUE DEFAULT uuidv7(),
    permitid uuid UNIQUE,
    permitexpiresat timestamptz,
    permitusedat timestamptz,
    recovery text CHECK (recovery IN ('Pending','Blocked','Reconciled')),
    savestate text CHECK (savestate IN ('Prepared','Replacing','Saved','Conflict','Unknown')),
    sealedjournal text,
    CHECK ((permitid IS NULL) = (permitexpiresat IS NULL)),
    CHECK (permitusedat IS NULL OR (permitid IS NOT NULL AND permitusedat < permitexpiresat)),
    CHECK (purpose='Save' OR savestate IS NULL),
    CHECK (purpose<>'Save' OR (commandoutcome IS NULL AND decision IS DISTINCT FROM 'Confirmed')),
    CHECK (settledat IS NULL OR (recovery IS DISTINCT FROM 'Pending' AND recovery IS DISTINCT FROM 'Blocked'
        AND COALESCE(savestate,'') NOT IN ('Prepared','Replacing','Unknown'))),
    UNIQUE (generation,id),
    UNIQUE (generation,operationkey),
    CHECK (decision IS DISTINCT FROM 'Confirmed' OR
        (dispatchedat IS NOT NULL AND settledat IS NOT NULL AND
         commandoutcome IS NOT DISTINCT FROM 'Succeeded' AND verification IS NOT DISTINCT FROM 'Verified')),
    CHECK (decision IS DISTINCT FROM 'Rejected' OR dispatchedat IS NULL)
);
CREATE UNIQUE INDEX hoststackattempts_active ON hoststackattempts(generation) WHERE settledat IS NULL;

-- Serialise project reservations even when two Platform rows name one daemon.
-- Existing non-Host projects keep their existing per-Platform semantics.
CREATE FUNCTION check_host_stack_reservation() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    daemon text;
BEGIN
    SELECT COALESCE(platformdescriptor->>'daemonId',platformdescriptor->>'DaemonId')
        INTO daemon FROM platforms WHERE id=NEW.platformid FOR SHARE;
    IF NULLIF(daemon,'') IS NOT NULL THEN
        PERFORM pg_advisory_xact_lock(hashtextextended(daemon || '/' || NEW.namespace, 213));
        IF EXISTS (SELECT FROM hoststacklinks WHERE daemonid=daemon AND project=NEW.namespace AND stackid<>NEW.stackid)
            OR (EXISTS (SELECT FROM hoststacklinks WHERE stackid=NEW.stackid) AND EXISTS (
                SELECT FROM stackswarmnamespacereservations r JOIN platforms p ON p.id=r.platformid
                WHERE r.namespace=NEW.namespace AND r.stackid<>NEW.stackid
                AND COALESCE(p.platformdescriptor->>'daemonId',p.platformdescriptor->>'DaemonId')=daemon)) THEN
            RAISE EXCEPTION 'Compose project reserved' USING ERRCODE='23505';
        END IF;
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER guard_host_stack_reservation BEFORE INSERT OR UPDATE OF platformid,namespace,stackid
    ON stackswarmnamespacereservations FOR EACH ROW EXECUTE FUNCTION check_host_stack_reservation();

-- Never promote inventory labels, a bulk project update or a stale upsert
-- to Host access. An association must already have an exact active decision.
CREATE FUNCTION guard_host_stack_container() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.stackid IS NOT NULL AND EXISTS (SELECT FROM stacks WHERE id=NEW.stackid AND stacksource='Host')
        AND NOT EXISTS (
            SELECT FROM hoststacklinks l JOIN hoststackmembers m ON m.generation=l.generation
            JOIN platforms p ON p.id=l.platformid
            WHERE l.stackid=NEW.stackid AND l.platformid=NEW.platformid AND l.project=NEW.stack
              AND COALESCE(p.platformdescriptor->>'daemonId',p.platformdescriptor->>'DaemonId')=l.daemonid
              AND m.containerid=NEW.dockercontainerid AND m.service=NEW.composeservicename
              AND m.replica::text=NEW.composereplicanumber AND m.retiredat IS NULL AND NOT m.suspended
              AND NOT NEW.isswarmtask AND NOT NEW.issystem AND NEW.deploymentid IS NULL
              AND (m.proof<>'Automatic' OR (l.grantrevision=m.grantrevision AND EXISTS (
                SELECT FROM hoststackdecisions d WHERE d.generation=l.generation AND d.kind='Automatic'
                  AND d.revision=m.grantrevision AND d.revokedat IS NULL)))
        ) THEN
        NEW.stackid := NULL;
    END IF;
    RETURN NEW;
END $$;

-- Observations and persistent vetoes never occupy an approved slot or
-- establish access. Several IDs may overlap during Compose recreation.
CREATE TABLE hoststackholds (
    id uuid PRIMARY KEY,
    generation uuid NOT NULL REFERENCES hoststacklinks(generation) ON DELETE CASCADE,
    service text NOT NULL CHECK (service <> ''),
    replica integer NOT NULL CHECK (replica > 0),
    containerid text CHECK (containerid ~ '^[0-9a-f]{64}$'),
    reason text NOT NULL CHECK (reason IN ('Candidate','Ambiguous','Declined','Storage','Quarantined')),
    scansequence bigint NOT NULL CHECK (scansequence >= 0),
    sealedevidence text NOT NULL,
    UNIQUE NULLS NOT DISTINCT (generation,service,replica,containerid,reason)
);

-- StackRelease.source retains its Git-only format. Only an independently
-- verified attempt can supply new Host release inputs.
ALTER TABLE stackreleases ADD UNIQUE (stackid,id);
CREATE TABLE hoststacksnapshots (
    releaseid uuid PRIMARY KEY,
    stackid uuid NOT NULL,
    generation uuid NOT NULL,
    attemptid uuid NOT NULL UNIQUE,
    rollbackof uuid,
    sealedinputs text NOT NULL,
    UNIQUE (generation,releaseid),
    FOREIGN KEY (generation,stackid) REFERENCES hoststacklinks(generation,stackid) ON DELETE CASCADE,
    FOREIGN KEY (stackid,releaseid) REFERENCES stackreleases(stackid,id) ON DELETE CASCADE,
    FOREIGN KEY (generation,attemptid) REFERENCES hoststackattempts(generation,id),
    FOREIGN KEY (generation,rollbackof) REFERENCES hoststacksnapshots(generation,releaseid),
    CHECK (rollbackof IS DISTINCT FROM releaseid)
);
ALTER TABLE hoststacklinks ADD FOREIGN KEY (generation,confirmedreleaseid)
    REFERENCES hoststacksnapshots(generation,releaseid) DEFERRABLE INITIALLY DEFERRED;

CREATE FUNCTION guard_host_snapshot() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (SELECT FROM hoststackattempts a JOIN stackreleases r ON r.id=NEW.releaseid
        WHERE a.id=NEW.attemptid AND a.generation=NEW.generation AND a.decision='Confirmed'
          AND a.purpose IN ('Apply','Rollback') AND (a.purpose='Rollback')=(NEW.rollbackof IS NOT NULL)
          AND a.permitusedat IS NOT NULL AND r.source IS NULL AND r.status<>'Created') THEN
        RAISE EXCEPTION 'Missing verified Host deployment' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER guard_host_snapshot BEFORE INSERT OR UPDATE OF releaseid,stackid,generation,attemptid,rollbackof
    ON hoststacksnapshots FOR EACH ROW EXECUTE FUNCTION guard_host_snapshot();

-- Invalidate existing projections as well as preventing new associations.
CREATE FUNCTION detach_host_member() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE containers c SET stackid=NULL FROM hoststacklinks l
        WHERE l.generation=OLD.generation AND c.stackid=l.stackid AND c.dockercontainerid=OLD.containerid;
    RETURN NULL;
END $$;
CREATE TRIGGER detach_host_member AFTER DELETE OR UPDATE OF suspended,retiredat,grantrevision,containerid,service,replica
    ON hoststackmembers FOR EACH ROW EXECUTE FUNCTION detach_host_member();

CREATE FUNCTION prevent_unsettled_host_removal() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT FROM hoststackattempts WHERE generation=OLD.generation AND settledat IS NULL) THEN
        RAISE EXCEPTION 'Host operation requires settlement' USING ERRCODE='23514';
    END IF;
    RETURN OLD;
END $$;
CREATE TRIGGER prevent_unsettled_host_removal BEFORE DELETE ON hoststacklinks
    FOR EACH ROW EXECUTE FUNCTION prevent_unsettled_host_removal();

-- Reads can outlive a permission grant, a Platform reconnect or an inventory
-- row. Re-evaluate the exact authority even if a projection is still cached.
CREATE FUNCTION verified_stack_owner(c containers) RETURNS uuid LANGUAGE plpgsql STABLE AS $$
BEGIN
    -- A standalone telemetry lookup must not even plan a query on the parent tables.
    IF c.stackid IS NULL THEN
        RETURN NULL;
    END IF;
    RETURN CASE
        WHEN EXISTS (SELECT FROM stacks s WHERE s.id=c.stackid AND s.stacksource<>'Host') THEN c.stackid
        WHEN c.dockernodeid IS NULL AND NOT c.isswarmtask AND NOT c.issystem
          AND NOT c.hascitadelownershiplabels AND c.deploymentid IS NULL
          AND c.projectionstalesince IS NULL AND c.projectionstalereason IS NULL
          AND EXISTS (
            SELECT FROM hoststacklinks l JOIN platforms p ON p.id=l.platformid
            JOIN hoststackmembers m ON m.generation=l.generation
            WHERE l.stackid=c.stackid AND l.platformid=c.platformid AND l.project=c.stack
              AND p.status='Online' AND NOT l.requiresreview
              AND COALESCE(p.platformdescriptor->>'daemonId',p.platformdescriptor->>'DaemonId')=l.daemonid
              AND m.containerid=c.dockercontainerid AND m.service=c.composeservicename
              AND m.replica::text=c.composereplicanumber AND m.retiredat IS NULL AND NOT m.suspended
              AND NOT EXISTS (SELECT FROM hoststackholds h WHERE h.generation=l.generation AND h.service=m.service AND h.replica=m.replica)
              AND NOT EXISTS (SELECT FROM hoststackattempts a WHERE a.generation=l.generation AND a.settledat IS NULL AND a.purpose IN ('Apply','Rollback'))
              AND (m.proof<>'Automatic' OR (l.grantrevision=m.grantrevision AND EXISTS (
                SELECT FROM hoststackdecisions d WHERE d.generation=l.generation AND d.kind='Automatic'
                  AND d.revision=m.grantrevision AND NOT d.pendingactivation AND d.revokedat IS NULL)))
          ) THEN c.stackid
    END;
END $$;

-- Only an association or an identity change can attach a row. Lifecycle
-- deltas on an existing row must stay independent of the parent tables.
CREATE TRIGGER guard_host_stack_container BEFORE INSERT OR UPDATE OF
    stackid, platformid, stack, dockercontainerid, composeservicename, composereplicanumber,
    dockernodeid, deploymentid, issystem, isswarmtask, hascitadelownershiplabels ON containers
    FOR EACH ROW WHEN (NEW.stackid IS NOT NULL) EXECUTE FUNCTION guard_host_stack_container();

-- A missed interval cannot be used to approve a new default network.
-- NULL is used only by the leased Core startup transaction. A surviving
-- member needs a new exact inventory before its access can resume. Never
-- turn a prior refusal, storage hold or revocation into a reconnect proof.
CREATE FUNCTION interrupt_host_observations(target uuid) RETURNS void LANGUAGE plpgsql AS $$
BEGIN
    UPDATE hoststacklinks SET continuitylost=true,lastempty=NULL,nextsourcecheck=now(),
        sourcesequence=sourcesequence+1,evidencerevision=evidencerevision+1
        WHERE target IS NULL OR platformid=target;
    UPDATE hoststackmembers m SET suspended=true,interrupted=true
        FROM hoststacklinks l WHERE m.generation=l.generation
          AND (target IS NULL OR l.platformid=target)
          AND NOT m.suspended AND m.retiredat IS NULL;
    DELETE FROM hoststackreviews WHERE target IS NULL OR platformid=target;
END $$;
CREATE FUNCTION invalidate_host_continuity() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM interrupt_host_observations(NEW.id);
    RETURN NULL;
END $$;
CREATE TRIGGER invalidate_host_continuity AFTER UPDATE OF status,address,connectortype ON platforms
    FOR EACH ROW WHEN (OLD.status IS DISTINCT FROM NEW.status OR OLD.address IS DISTINCT FROM NEW.address
        OR OLD.connectortype IS DISTINCT FROM NEW.connectortype)
    EXECUTE FUNCTION invalidate_host_continuity();

-- A reconnect changes the executor authority even while Docker stays online.
CREATE FUNCTION invalidate_host_agent_reviews() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE target uuid;
BEGIN
    IF TG_TABLE_NAME='edgeagentbindings' THEN
        target:=NEW.platformid;
    ELSE
        target:=NEW.targetid;
    END IF;
    PERFORM interrupt_host_observations(target);
    RETURN NULL;
END $$;
CREATE TRIGGER invalidate_host_edge_reviews AFTER UPDATE ON edgeagentbindings
    FOR EACH ROW WHEN (NEW.resourcetype='Platform' AND
        (OLD.lastconnectedatutc IS DISTINCT FROM NEW.lastconnectedatutc OR OLD.revokedatutc IS DISTINCT FROM NEW.revokedatutc
        OR OLD.connectionstatus IS DISTINCT FROM NEW.connectionstatus OR OLD.agentfingerprint IS DISTINCT FROM NEW.agentfingerprint))
    EXECUTE FUNCTION invalidate_host_agent_reviews();
CREATE TRIGGER invalidate_host_direct_reviews AFTER UPDATE ON directagentenrollments
    FOR EACH ROW WHEN (NEW.targetkind='Platform' AND OLD.revision IS DISTINCT FROM NEW.revision)
    EXECUTE FUNCTION invalidate_host_agent_reviews();

-- Coalesce Docker inventory hints across Local, Direct and Edge. The leased
-- reader still acquires its own complete scan. Skip busy links to avoid
-- reversing the link/container lock order in an inventory transaction.
CREATE FUNCTION schedule_host_inventory_check() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    target uuid;
    project_name text;
BEGIN
    IF TG_OP='DELETE' THEN
        target:=OLD.platformid;
        project_name:=OLD.stack;
    ELSE
        target:=NEW.platformid;
        project_name:=NEW.stack;
    END IF;
    IF project_name IS NOT NULL THEN
        UPDATE hoststacklinks SET nextsourcecheck=now()+interval '3 seconds'
        WHERE stackid IN (
            SELECT l.stackid FROM hoststacklinks l
            WHERE l.platformid=target AND l.project=project_name
              AND l.nextsourcecheck>now()+interval '3 seconds'
            FOR UPDATE SKIP LOCKED
        );
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER schedule_host_inventory_check AFTER INSERT OR DELETE ON containers
    FOR EACH ROW EXECUTE FUNCTION schedule_host_inventory_check();

-- Keep only bounded, operation-local contrary evidence. Inventory writers
-- never need to wait for the attempt or link row held by settlement.
CREATE TABLE hoststackwatches (
    attemptid uuid PRIMARY KEY REFERENCES hoststackattempts(id) ON DELETE CASCADE,
    daemonid text NOT NULL,
    project text NOT NULL,
    seen text[] NOT NULL DEFAULT '{}' CHECK (cardinality(seen)<=1024),
    removed text[] NOT NULL DEFAULT '{}' CHECK (cardinality(removed)<=512),
    lost boolean NOT NULL DEFAULT false,
    UNIQUE (daemonid,project)
);

CREATE FUNCTION observe_host_turnover() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP='UPDATE' AND (OLD.stack,OLD.platformid,OLD.dockercontainerid)
        IS NOT DISTINCT FROM (NEW.stack,NEW.platformid,NEW.dockercontainerid) THEN
        IF NEW.projectionstalesince IS NOT NULL OR NEW.projectionstalereason IS NOT NULL THEN
            UPDATE hoststackwatches w SET lost=true FROM platforms p
            WHERE w.project=NEW.stack AND p.id=NEW.platformid
              AND w.daemonid=COALESCE(p.platformdescriptor->>'daemonId',p.platformdescriptor->>'DaemonId');
        END IF;
        RETURN NULL;
    END IF;
    IF TG_OP<>'INSERT' AND OLD.stack IS NOT NULL THEN
        UPDATE hoststackwatches w SET
            removed=CASE WHEN cardinality(removed)<512 THEN array_append(removed,OLD.dockercontainerid) ELSE removed END,
            lost=cardinality(removed)>=512
        FROM platforms p WHERE w.project=OLD.stack AND p.id=OLD.platformid AND NOT w.lost
          AND w.daemonid=COALESCE(p.platformdescriptor->>'daemonId',p.platformdescriptor->>'DaemonId')
          AND NOT OLD.dockercontainerid=ANY(removed);
    END IF;
    IF TG_OP<>'DELETE' AND NEW.stack IS NOT NULL THEN
        UPDATE hoststackwatches w SET
            seen=CASE WHEN cardinality(seen)<1024 THEN array_append(seen,NEW.dockercontainerid) ELSE seen END,
            lost=cardinality(seen)>=1024 OR NEW.projectionstalesince IS NOT NULL OR NEW.projectionstalereason IS NOT NULL
        FROM platforms p WHERE w.project=NEW.stack AND p.id=NEW.platformid AND NOT w.lost
          AND w.daemonid=COALESCE(p.platformdescriptor->>'daemonId',p.platformdescriptor->>'DaemonId')
          AND NOT NEW.dockercontainerid=ANY(seen);
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER observe_host_turnover AFTER INSERT OR DELETE OR UPDATE OF
    platformid,stack,dockercontainerid,projectionstalesince,projectionstalereason ON containers
    FOR EACH ROW EXECUTE FUNCTION observe_host_turnover();

-- A direct file selection belongs to one administrator until the link transaction
-- consumes it. Linked mappings live and die with that one Host Stack.
CREATE TABLE hoststackprojectpaths (
    id uuid PRIMARY KEY,
    platformid uuid NOT NULL REFERENCES platforms(id) ON DELETE CASCADE,
    daemonid text NOT NULL CHECK (daemonid <> ''),
    stackid uuid UNIQUE REFERENCES hoststacklinks(stackid) ON DELETE CASCADE,
    actorid uuid,
    credentialid uuid,
    sessionid uuid,
    expiresat timestamptz,
    directory jsonb NOT NULL CHECK (jsonb_typeof(directory)='object'),
    CHECK ((stackid IS NULL AND actorid IS NOT NULL AND credentialid IS NOT NULL
            AND sessionid IS NOT NULL AND expiresat IS NOT NULL)
        OR (stackid IS NOT NULL AND actorid IS NULL AND credentialid IS NULL
            AND sessionid IS NULL AND expiresat IS NULL))
);
CREATE INDEX hoststackprojectpaths_expiry ON hoststackprojectpaths(expiresat) WHERE stackid IS NULL;
