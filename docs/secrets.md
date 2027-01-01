# Keeping secrets out of git

A collection is committed, so a password or token written into it is in
the repository's history for good, for everyone who has it. Hermetic
helps keep them out.

## Where a secret goes instead

Put it in a `.env` file next to the collection, and write
`{{process.env.NAME}}` where it's used (or in [the keychain](#the-keychain)):

```sh
# .env  (git-ignored)
API_TOKEN=abc123
```

```
auth:bearer {
  token: {{process.env.API_TOKEN}}
}
```

This works in every format: Bruno, OpenCollection YAML, `.http` files and
Hermetic's `.toml` files. The `.env` file is looked for next to the
requests and in the folders above, up to the top of the git repository.
An environment variable of the same name works too, which is how CI
gives it (`API_TOKEN=... hermetic test api/`).

Add `.env` to `.gitignore`. `hermetic test` warns when the `.env` it
reads isn't ignored.

## The keychain

A secret can also live in the operating system's keychain (Keychain on
macOS, Credential Manager on Windows, GNOME Keyring or KWallet on
Linux), where it's encrypted and in no file at all:

```sh
hermetic keychain set API_TOKEN     # asks for the value, hidden
pass show api | hermetic keychain set API_TOKEN
hermetic keychain rm API_TOKEN
```

```
auth:bearer {
  token: {{keychain.API_TOKEN}}
}
```

The value is typed at a hidden prompt or piped in, never given as an
argument (which would leave it in the shell's history). It's filed under
the service name `hermetic`, so it shows in the system's own keychain
app too.

A machine with no keychain (a server, a container, most CI) says so when
a request needs one. There, give the secret as an environment variable
instead: keep `{{process.env.API_TOKEN}}` in the collection if it runs
in both places.

## Checking a collection

```sh
hermetic secrets            # this folder
hermetic secrets api/ tests/login.toml
```

lists what looks like a secret written out, as `file:line: what`, and a
`.env` file git would commit. It exits with 1 if it finds any, so it
works as a pre-commit hook or a CI step. Values are never printed.

It finds:

- fields named like a secret (`password`, `token`, `client_secret`,
  `api_key`, `Authorization`...) with a value written out, in any of the
  formats;
- keys with a recognisable shape, wherever they are: GitHub, Stripe,
  Slack and AWS keys, private keys and signed tokens (JWTs).

A `{{variable}}` is never a finding. Recorded responses (cassettes) are
checked too, since a recording of a real login holds its token.

A value that's fine to commit, like a test-only secret, can say so on its
line:

```toml
stripe_secret = "whsec_test_only" # hermetic:allow-secret
```

## In the app

Saving asks first when it would write a new secret into a file git
commits: **Go back** to take it out, or **Save anyway**. It asks once per
value, in the request editor, folder settings and the Editor screen, and
never for `.env` files or folders that aren't in a git repository.

## OAuth 2 tokens

Tokens from signing in in the browser are kept in your cache folder, not
the collection: see [auth.md](auth.md#signing-in-in-the-browser).
