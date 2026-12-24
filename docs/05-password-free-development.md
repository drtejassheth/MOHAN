# Password-free sign-in while MOHAN is being built

> **Update (2026-12-24):** password sign-in is now built for real hospitals. What this page describes applies
> to the **demonstration** only: once a hospital is set up it signs in with passwords, and the demonstration
> is closed unless the owner opens it for training. See [15-running-a-real-hospital.md](15-running-a-real-hospital.md).

**Decision (2026-11-27):** the app opens without a password until the application is complete;
password-assisted sign-in (and later the hospital identity provider) is added back at the end.

## How it behaves

- Opening MOHAN signs in automatically as the last account used (first time: `master.demo`, all access).
- Click your name in the top bar → **View MOHAN as…** → choose any person. No password is asked.
  This is how to check what a nurse, doctor, front office or auditor can and cannot do.
- If a session times out (30 min idle, 8 h absolute) the app quietly signs in again.
- The banner reads *NO PASSWORD (THIS COMPUTER ONLY)* so the mode is always visible.

## What did not change

- Every request still carries a session; roles, permissions, facility scoping, break-glass and audit are
  enforced exactly as before. Only *how the person is identified* changed.
- Each password-free sign-in is audited with identity provider `dev-open`.
- The password sign-in endpoint, screen and tests remain and still pass.

## When it is switched on

| Server | Password-free sign-in |
| --- | --- |
| Embedded development database, address 127.0.0.1 (what `Open MOHAN.command` runs) | **On** |
| Real PostgreSQL (`DATABASE_URL`) | Off (force with `MOHAN_OPEN_ACCESS=1`, still only on 127.0.0.1) |
| Any non-loopback `HOST` (hospital network) | **Always off** — `MOHAN_OPEN_ACCESS=1` is refused |
| `MOHAN_OPEN_ACCESS=0` | Off |

When it is off, the desktop app shows the normal password screen.

## Code

- Server: `crates/mohan-api/src/platform/auth.rs` (`open_login`, `open_users`), routes `GET/POST /v1/auth/open`
  in `app.rs`, switch in `main.rs` (`open_access_allowed`).
- Desktop: `crates/mohan-desktop/src/app.rs` (`open_sign_in`, `Opening`, `SwitchUser`).
- Tests: `crates/mohan-api/tests/open_access.rs`.

## Before go-live (to restore password sign-in)

1. Run the server with a real database (password-free sign-in turns itself off), or delete the
   `/v1/auth/open` routes and `open_login`.
2. Replace the dev-local password sign-in with OIDC + PKCE and MFA (see `auth.rs` header).
