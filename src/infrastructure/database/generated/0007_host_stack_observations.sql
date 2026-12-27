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
