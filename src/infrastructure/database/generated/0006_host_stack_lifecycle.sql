-- Created remains the import descriptor. Editing a selection never mutates
-- it, nor does an old Stack status confer a confirmed Host release.
ALTER TABLE hoststacklinks
    ADD COLUMN desiredselection jsonb,
    ADD COLUMN selectionrevision bigint NOT NULL DEFAULT 0 CHECK (selectionrevision >= 0),
    ADD COLUMN evidencerevision bigint NOT NULL DEFAULT 0 CHECK (evidencerevision >= 0),
    ADD COLUMN importmapping text,
    ADD COLUMN sealedgraph text,
    ADD COLUMN sealedapplied text,
    ADD COLUMN lastempty timestamptz,
    ADD COLUMN continuitylost boolean NOT NULL DEFAULT true,
    ADD COLUMN requiresreview boolean NOT NULL DEFAULT false,
    ADD UNIQUE (generation, stackid);
UPDATE hoststacklinks l SET desiredselection=r.spec, importmapping=l.mappingrevision
    FROM stacks s JOIN stackreleases r ON r.id=s.currentstackreleaseid AND r.stackid=s.id
    WHERE s.id=l.stackid AND l.platformid=r.platformid AND s.stacksource='Host' AND r.status='Created';
ALTER TABLE hoststacklinks ALTER COLUMN desiredselection SET NOT NULL,
    ALTER COLUMN importmapping SET NOT NULL;

ALTER TABLE hoststackdecisions ADD COLUMN decisionid uuid NOT NULL UNIQUE DEFAULT uuidv7(),
    ADD COLUMN pendingactivation boolean NOT NULL DEFAULT false CHECK (NOT pendingactivation OR kind='Automatic'),
    ADD COLUMN observedcontinuity bytea CHECK(kind='Automatic' AND octet_length(observedcontinuity)=32 OR observedcontinuity IS NULL);
ALTER TABLE hoststackmembers ADD COLUMN memberid uuid NOT NULL UNIQUE DEFAULT uuidv7(),
    ADD COLUMN interrupted boolean NOT NULL DEFAULT false;
-- A five-minute handle from the previous review format must not acquire
-- authority through an upgrade. It contains no persistent user changes.
DELETE FROM hoststackreviews;
ALTER TABLE hoststackreviews ADD COLUMN issuedat timestamptz NOT NULL DEFAULT now(),
    ADD CHECK (expiresat>issuedat AND expiresat<=issuedat+interval '5 minutes'),
    DROP CONSTRAINT hoststackreviews_purpose_check,
    ADD CONSTRAINT hoststackreviews_purpose_check CHECK (purpose IN
        ('Link','Import','Relink','Selection','Mapping','DataIdentity','ResolveSave','ResolveAttempt','Members','Automatic','Deployment','Open','Save','Apply','Rollback'));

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

ALTER TABLE hoststackattempts
    DROP CONSTRAINT hoststackattempts_purpose_check,
    ADD CONSTRAINT hoststackattempts_purpose_check CHECK (purpose IN ('Apply','Rollback','Save','State')),
    ADD COLUMN observedids text[] CHECK (cardinality(observedids)<=512),
    ADD COLUMN executorboot uuid,
    ADD COLUMN executor text CHECK(executor IN ('Local','Agent','EdgeAgent')),
    ADD COLUMN membercursor integer NOT NULL DEFAULT 0 CHECK (membercursor BETWEEN 0 AND 512),
    ADD CHECK (purpose='State' OR membercursor=0),
    ADD CHECK (purpose<>'State' OR decision IS DISTINCT FROM 'Confirmed'),
    ADD COLUMN planid uuid NOT NULL UNIQUE DEFAULT uuidv7(),
    ADD COLUMN permitid uuid UNIQUE,
    ADD COLUMN permitexpiresat timestamptz,
    ADD COLUMN permitusedat timestamptz,
    ADD COLUMN recovery text CHECK (recovery IN ('Pending','Blocked','Reconciled')),
    ADD COLUMN savestate text CHECK (savestate IN ('Prepared','Replacing','Saved','Conflict','Unknown')),
    ADD COLUMN sealedjournal text,
    ADD CHECK ((permitid IS NULL) = (permitexpiresat IS NULL)),
    ADD CHECK (permitusedat IS NULL OR (permitid IS NOT NULL AND permitusedat < permitexpiresat)),
    ADD CHECK (purpose='Save' OR savestate IS NULL),
    ADD CHECK (purpose<>'Save' OR (commandoutcome IS NULL AND decision IS DISTINCT FROM 'Confirmed')),
    ADD CHECK (settledat IS NULL OR (recovery IS DISTINCT FROM 'Pending' AND recovery IS DISTINCT FROM 'Blocked'
        AND COALESCE(savestate,'') NOT IN ('Prepared','Replacing','Unknown')));

-- StackRelease.source retains its Git-only format. Only an independently
-- verified attempt can supply new Host release inputs.
ALTER TABLE stackreleases ADD UNIQUE (stackid,id);
ALTER TABLE hoststackattempts ADD UNIQUE (generation,id);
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
DROP TRIGGER guard_host_stack_container ON containers;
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
