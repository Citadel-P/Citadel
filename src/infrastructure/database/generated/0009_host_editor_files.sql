-- Remember files created through the linked Stack editor without changing
-- its deployed snapshot. File contents stay on the host and in encrypted history.
ALTER TABLE stackhostsources ADD COLUMN editorfiles jsonb NOT NULL DEFAULT '{}'
    CHECK (jsonb_typeof(editorfiles) = 'object'
       AND jsonb_array_length(jsonb_path_query_array(editorfiles, '$.*')) <= 64);
