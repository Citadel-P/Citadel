ALTER TABLE secretdefinitions ADD COLUMN isinline boolean NOT NULL DEFAULT false;
ALTER TABLE secretusegrants ADD COLUMN consumerowned boolean NOT NULL DEFAULT false;

UPDATE secretdefinitions d SET isinline=true
WHERE EXISTS (SELECT FROM secretusegrants g WHERE g.secretid=d.id AND g.ownerbindingid IS NOT NULL);
UPDATE secretusegrants SET consumerowned=true WHERE ownerbindingid IS NOT NULL;
ALTER TABLE secretusegrants DROP COLUMN ownerbindingid;

CREATE INDEX ix_secretusegrants_target ON secretusegrants (scope, resourceid, secretid);
