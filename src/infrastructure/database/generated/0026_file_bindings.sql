-- Source choices belong to immutable revisions, never to public release summaries.
ALTER TABLE stackfilerevisions ADD COLUMN encryptedbindings text;
ALTER TABLE workloadconfigfiles ADD COLUMN bindings jsonb NOT NULL DEFAULT '[]'::jsonb
    CHECK (jsonb_typeof(bindings) = 'array');
