-- The OIDC `sub` an account is linked to: SSO logins find the account by it,
-- not by the name the IdP sends (OIDC Core 5.7: preferred_username is not
-- unique). NULL until the account's first SSO login links it.
-- `sso_grace_until`: until then an SSO login with the account's name links it.
-- Set once, here, to the expiry of the account's latest SSO session from
-- before identities were linked, so a logout does not end it. On a re-run the
-- first ALTER raises duplicate_column and the whole block is skipped.
DO $$ BEGIN
    ALTER TABLE users ADD COLUMN sso_subject TEXT;
    ALTER TABLE users ADD COLUMN sso_grace_until TIMESTAMPTZ;
    UPDATE users SET sso_grace_until = (
        SELECT MAX(s.expires_at) FROM sessions s
        WHERE s.user_id = users.id AND left(s.token, 4) = 'sso-'
    );
EXCEPTION WHEN duplicate_column THEN NULL;
END $$;

CREATE UNIQUE INDEX IF NOT EXISTS idx_users_sso_subject ON users (sso_subject)
    WHERE sso_subject IS NOT NULL;
