-- Initialized under the Core lease before serving MFA requests. The random
-- recovery seed is encrypted with the active field key and survives rotation.
ALTER TABLE instancesetupstates ADD COLUMN protectedrecoveryseed text;
