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
