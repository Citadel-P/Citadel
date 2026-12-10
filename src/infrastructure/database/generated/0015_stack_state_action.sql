-- The requested Stack state command, kept with stateoperationid for recovery and Activity.
ALTER TABLE stacks ADD COLUMN stateaction text
    CHECK (stateaction IN ('Start','Stop','Pause','Resume','Restart'));
