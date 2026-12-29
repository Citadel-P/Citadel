-- The first full Apply replaces the adopted comparison baseline. Both the
-- request and inventory recovery must invalidate its image check atomically.
adopteddesiredspechash=CASE WHEN operationkind='Apply' THEN NULL ELSE adopteddesiredspechash END,
autoupdatestate_lastcheckedat=CASE WHEN operationkind='Apply' AND lastappliedspec IS NULL THEN '-infinity' ELSE autoupdatestate_lastcheckedat END,
autoupdatestate_imagedetails=CASE WHEN operationkind='Apply' THEN NULL ELSE autoupdatestate_imagedetails END,
autoupdatestate_status=CASE WHEN operationkind='Apply' AND lastappliedspec IS NULL THEN 'Unknown' ELSE autoupdatestate_status END,
autoupdatestate_currentdigest=CASE WHEN operationkind='Apply' AND lastappliedspec IS NULL THEN NULL ELSE autoupdatestate_currentdigest END,
autoupdatestate_remotedigest=CASE WHEN operationkind='Apply' AND lastappliedspec IS NULL THEN NULL ELSE autoupdatestate_remotedigest END,
autoupdatestate_lasterror=CASE WHEN operationkind='Apply' AND lastappliedspec IS NULL THEN NULL ELSE autoupdatestate_lasterror END,
