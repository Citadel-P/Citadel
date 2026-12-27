-- Only explicit administrative approval grants live read-only discovery.
CREATE TABLE hoststackdirectories (
    id uuid PRIMARY KEY,
    platformid uuid NOT NULL REFERENCES platforms(id) ON DELETE CASCADE,
    daemonid text NOT NULL CHECK (daemonid <> ''),
    rootid text NOT NULL CHECK (rootid ~ '^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$'),
    hostpath text NOT NULL CHECK (left(hostpath,1)='/' AND octet_length(hostpath) BETWEEN 2 AND 1025),
    directoryidentity text NOT NULL CHECK (directoryidentity <> ''),
    UNIQUE (platformid, daemonid, rootid),
    UNIQUE (platformid, daemonid, hostpath)
);
