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
    purpose text NOT NULL CHECK (purpose IN ('Link','Import','Relink','Automatic','Deployment','Save','Apply','Rollback')),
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
    purpose text NOT NULL CHECK (purpose IN ('Save','Apply','Rollback')),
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
CREATE TRIGGER guard_host_stack_container BEFORE INSERT OR UPDATE ON containers
    FOR EACH ROW WHEN (NEW.stackid IS NOT NULL) EXECUTE FUNCTION guard_host_stack_container();
