# Password Management

rpodder provides multiple ways to manage passwords, designed to work with both local and SSO users.

## Self-service password change

Any authenticated user can change their password from **Account** (`/account`):

- **Local users**: provide the current password + new password
- **SSO users**: leave "Current Password" blank, just enter the new password. This works only in a session opened through SSO; any other session gets 403 without the current password

Changing the password logs out every other browser and app that uses a session cookie; they have to log in again. Apps that send the password with every request (HTTP Basic Auth) just need the new password. The same happens after a password reset or when an admin sets the password.

App passwords keep working after a self-service change. A password reset by email, or an admin setting the password of another user, deletes all of the user's app passwords and the sessions created with them, so an app password an intruder created doesn't survive the recovery.

API:

```bash
# With old password
curl -X POST "http://localhost:3005/api/2/me/password" \
  -b "sessionid=your-session" \
  -H "Content-Type: application/json" \
  -d '{"old_password": "current", "new_password": "newpass123"}'

# SSO user (no old password)
curl -X POST "http://localhost:3005/api/2/me/password" \
  -b "sessionid=your-session" \
  -H "Content-Type: application/json" \
  -d '{"new_password": "newpass123"}'
```

## Self-service password reset

Users can reset their password via email from the login page:

1. Click **Forgot password?** on the login page
2. Enter email address
3. Receive an email with a reset link (valid 24 hours)
4. Click the link, enter a new password

!!! note "Anti-enumeration"
    The reset endpoint always returns success, even if no account with that email exists. This prevents attackers from discovering which emails are registered.

Requires SMTP to be configured. See [Configuration](../getting-started/configuration.md#smtp-email).

## Admin password management

Admins have two options in the Users list at the bottom of Server settings (the gear in the top bar):

### Set password directly

Click **Set password** next to a user → enter a new password. Useful when:

- The user doesn't have an email address
- SMTP is not configured
- You need to grant immediate access

API:

```bash
curl -X POST "http://localhost:3005/api/admin/users/someuser/password" \
  -b "sessionid=admin-session" \
  -H "Content-Type: application/json" \
  -d '{"password": "temppass123"}'
```

### Send password reset email

Click **Reset password** next to a user (only shown if the user has an email). An email is sent with a reset link.

API:

```bash
curl -X POST "http://localhost:3005/api/admin/users/someuser/reset-password" \
  -b "sessionid=admin-session"
```

## Password requirements

- Minimum 4 characters
- No complexity requirements (we trust users to make reasonable choices)
- Passwords are hashed with Argon2id before storage

## How tokens work

Password reset tokens are stored in the `sessions` table with a `reset-` prefix and a 24-hour expiry. When a user confirms the reset:

1. The token is looked up in the sessions table
2. If found and not expired, the password is updated
3. The token is deleted (one-time use)

Account activation tokens work the same way, with an `activate-` prefix and 48-hour expiry.
