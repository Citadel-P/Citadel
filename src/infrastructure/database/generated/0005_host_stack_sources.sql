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
