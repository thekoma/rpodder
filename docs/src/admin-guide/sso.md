# SSO / OAuth2

rpodder supports Single Sign-On via any OpenID Connect (OIDC) provider. Tested with Authentik, but should work with Keycloak, Dex, Google, Azure AD, and others.

## How it works

1. User clicks **Sign in with {provider}** on the login page
2. rpodder redirects to the OIDC provider's authorization endpoint, with a PKCE challenge (S256) and a nonce
3. User authenticates with the provider
4. Provider redirects back to rpodder with an authorization code
5. rpodder exchanges the code (with the PKCE verifier) for tokens, checks the ID token and reads the user's claims
6. rpodder logs in the account linked to the user's identity at the provider, or links or creates one (see [Accounts and identities](#accounts-and-identities))
7. A session cookie is set and the user is redirected to the home page

## Configuration

Set these environment variables:

```bash
RPODDER_OAUTH_ISSUER_URL=https://sso.example.com/application/o/rpodder/
RPODDER_OAUTH_CLIENT_ID=your-client-id
RPODDER_OAUTH_CLIENT_SECRET=your-client-secret
RPODDER_OAUTH_PROVIDER_NAME=Authentik
RPODDER_BASE_URL=https://podcast.example.com
```

The `BASE_URL` is critical — it's used to construct the OAuth callback URL: `{BASE_URL}/auth/sso/callback`. An SSO login started on any other address (LAN IP, `.local` name) is first redirected to `BASE_URL`, and finishes there.

## Provider setup

### Authentik

1. In Authentik, create a new **OAuth2/OpenID Provider**
2. Set the redirect URI to `https://podcast.example.com/auth/sso/callback`
3. Scopes: `openid`, `profile`, `email`, `groups` (if using admin group mapping)
4. Create an Application and link it to the provider
5. Copy the Client ID, Client Secret, and Issuer URL

### Keycloak

1. Create a new Client in your realm
2. Client Protocol: `openid-connect`
3. Access Type: `confidential`
4. Valid Redirect URIs: `https://podcast.example.com/auth/sso/callback`
5. Copy the Client ID and Client Secret from the Credentials tab

### Other providers

Any OIDC-compliant provider should work. rpodder uses the OIDC discovery endpoint (`{issuer}/.well-known/openid-configuration`) to find the authorization, token, and userinfo endpoints automatically.

## Accounts and identities

rpodder knows an SSO user by the provider's `sub` claim, the user's permanent id at the provider, and stores it on the account at the first SSO login. Later logins find the account by `sub`, so renaming the user at the provider changes nothing in rpodder.

The account name is the `preferred_username` claim, or the `sub` when the provider sends none. At the first SSO login of an identity:

- **No account has that name**: rpodder creates it and links it.
- **An account with that name exists and is not linked yet**: rpodder links it only if the browser is signed in to that account, or the account is active and in its SSO grace (see [Upgrading from 2026.11](#upgrading-from-202611)). Otherwise the login is refused with a page that asks the user to sign in with the password in a new tab and then come back and sign in with SSO again (`/auth/sso/login`) in the same browser: that links the two.
- **That account is linked to another identity**: the login is refused, with a page that says the account belongs to another provider account.

A name alone never logs anyone into an existing account, so a provider user who happens to share the name of a local admin does not become that admin. A matching email address does not link either: rpodder does not verify the addresses accounts register with.

### Upgrading from 2026.11

Accounts that signed in through SSO before 2026.12 are not linked yet. The upgrade gives each account with an unexpired SSO session a grace, which ends when its latest SSO session would expire (sessions last `RPODDER_SESSION_DURATION_DAYS`, 90 days by default). Until then the account is linked at its next SSO login, even if the user has logged out since. The grace is set once, at the upgrade, and never extended.

An SSO user whose grace has ended, or who had no unexpired SSO session at the upgrade (for example one who had logged out everywhere), is refused. SSO accounts have no password they know, so an admin sets one (`POST /api/admin/users/{username}/password`, or the Users list in Server settings); the user signs in with it once, then opens `/auth/sso/login` in the same browser (the refusal page links it), which links the account.

The grace belongs to the account, not to one identity: until it ends, the first provider user who signs in with the account's name links it, as any provider user with that name could sign in to it before 2026.12. If you suspect that someone else's provider user signed in to an account, revoke its sessions before upgrading (set its password, or deactivate and reactivate it): the upgrade then gives it no grace, and it links only from a browser signed in with its password. Revoking sessions after the upgrade does not end the grace; to close it, link the account to its owner: set a password, they sign in with it and then use SSO in the same browser. A deactivated account does not link through the grace.

The ID token from the token endpoint must name the provider as `iss` and the client id in `aud`, must not have expired (60 seconds of leeway), and must carry the nonce of the login. When the provider has a userinfo endpoint, its `sub` must match the ID token's. A login that fails one of these checks returns 401.

## Admin group mapping

If your OIDC provider sends group information in the `groups` claim (most do), you can automatically grant admin privileges:

```bash
RPODDER_OAUTH_ADMIN_GROUP=admins
```

When a user logs in via SSO:

- If they belong to the `admins` group → they become admin
- If they don't (or were removed from the group) → admin role is revoked
- This check happens on **every login**, so group changes are reflected immediately

rpodder requests the `groups` scope when this setting is configured.

## SSO users and passwords

SSO users are created with a random password hash (a UUID). They can:

- **Log in via SSO only** — they don't need a local password
- **Set a local password** — from the Account page (`/account`), they can set a password without providing the "old password" (since they never had one). This enables them to also log in with username/password or use podcast clients that require HTTP Basic Auth
- **Have an admin set their password** — from the Users list in Server settings (the gear in the top bar)

!!! tip "Best practice for podcast apps"
    If your users primarily authenticate via SSO but also need to use podcast apps (which require HTTP Basic Auth), have them set a local password from the Account page after their first SSO login.

## SSO info endpoint

The web UI checks `/auth/sso/info` to determine whether to show the SSO button:

```bash
curl http://localhost:3005/auth/sso/info
```

```json
{
  "enabled": true,
  "provider_name": "Authentik",
  "registration": "open"
}
```
