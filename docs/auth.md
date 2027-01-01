# Auth

Hermetic sends the auth a Bruno or OpenCollection request asks for, set on
the request, or on its folder or collection and inherited. In the app, pick
it on the request's **Auth** tab, or a folder's or collection's settings.

| Mode | How it's sent |
| --- | --- |
| Basic | `Authorization: Basic …` |
| Bearer token | `Authorization: Bearer …` |
| API key | A header, or a query parameter |
| Digest | Answers the server's 401 challenge and sends the request again |
| OAuth 2 | Fetches a token first, and keeps it for the run |
| AWS Signature v4 | Signs the request as it goes |

Every field can use variables, so secrets stay out of git: write
`{{process.env.CLIENT_SECRET}}` and keep the value in a `.env` file that
git ignores.

## Digest

```
auth:digest {
  username: ada
  password: {{process.env.DIGEST_PASSWORD}}
}
```

Hermetic sends the request, and when the server answers 401 with a
`WWW-Authenticate: Digest` challenge, it works out the answer (RFC 7616:
MD5, SHA-256 and their `-sess` forms, `qop=auth`) and sends the request
once more. The report shows the second exchange.

## OAuth 2

```
auth:oauth2 {
  grant_type: client_credentials
  access_token_url: https://auth.example.com/oauth/token
  client_id: my-app
  client_secret: {{process.env.CLIENT_SECRET}}
  scope: read write
  credentials_placement: body
  token_placement: header
  token_header_prefix: Bearer
}
```

- **Grants**: `client_credentials`, `password` (add `username` and
  `password`), and `authorization_code`, which signs in in the browser
  ([below](#signing-in-in-the-browser)).
- **`credentials_placement`**: `body` sends the client ID and secret in
  the form; `basic_auth_header` sends them as Basic auth.
- **`token_placement`**: `header` (with `token_header_prefix`, `Bearer` by
  default) or `url`, which adds `access_token=` to the query.

The token is fetched once and kept in memory until it runs out
(`expires_in`), so a run of many requests asks for it once. A changed
secret, scope or user fetches a new one. If the token URL says no, the
test fails with what it said, for example
`got 401: {"error":"invalid_client"}`.

### Signing in in the browser

```
auth:oauth2 {
  grant_type: authorization_code
  authorization_url: https://auth.example.com/authorize
  access_token_url: https://auth.example.com/oauth/token
  callback_url: http://127.0.0.1:7777/callback
  client_id: my-app
  scope: openid profile
  pkce: true
}
```

The first time a request needs the token, Hermetic opens the browser at
`authorization_url` to sign in, listens on `callback_url` for the browser
to come back, checks `state` and trades the code for a token. With `pkce:
true` it adds a PKCE challenge (S256), so no client secret is needed.

- `callback_url` must be on this machine (`http://127.0.0.1:PORT/...` or
  `localhost`), and registered with the provider as a redirect URL.
- The token (and refresh token) is kept for later runs in your cache
  folder, never in the collection: `~/.cache/hermetic/oauth2-tokens.json`
  on Linux, `~/Library/Caches/hermetic` on macOS and
  `%LOCALAPPDATA%\hermetic` on Windows, readable by you only. When it runs
  out it's refreshed; if that fails, the browser opens again. Delete the
  file to sign out.
- When `CI` is set there's no browser: the test fails, saying to use
  `client_credentials` there.
- `state` can be fixed; otherwise it's random.

In OpenCollection YAML, OAuth 2 keeps its own shape (`flow`,
`credentials`, `resourceOwner`, `tokenConfig`); Hermetic reads and writes
it that way.

## AWS Signature v4

```
auth:awsv4 {
  accessKeyId: {{process.env.AWS_ACCESS_KEY_ID}}
  secretAccessKey: {{process.env.AWS_SECRET_ACCESS_KEY}}
  sessionToken: {{process.env.AWS_SESSION_TOKEN}}
  service: execute-api
  region: eu-west-2
}
```

Hermetic signs the method, path, query, headers and body
(`x-amz-date`, `x-amz-content-sha256` and, with a session token,
`x-amz-security-token`), checked against AWS's own test suite.

## TOML and .http files

Write the header yourself, for example
`headers = { Authorization = "Bearer {{token}}" }` in TOML, or
`Authorization: Basic {{user}} {{password}}` in a `.http` file. Digest,
OAuth 2 and AWS Signature are for Bruno and OpenCollection files for now.
