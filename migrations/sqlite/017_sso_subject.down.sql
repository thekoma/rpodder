-- Reverts 017_sso_subject.
DROP INDEX IF EXISTS idx_users_sso_subject;
ALTER TABLE users DROP COLUMN sso_grace_until;
ALTER TABLE users DROP COLUMN sso_subject;
