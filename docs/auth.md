# Auth

Hermetic sends the auth a request asks for, in every format it reads:
Bruno, OpenCollection YAML, Hermetic's `.toml` and `.http` files. Auth is
set on the request, or on its folder or collection and inherited. In the
app, pick it on the request's **Auth** tab, or in a folder's or
collection's settings.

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

The examples below are Bruno's `.bru` blocks. The same settings in the
other formats are at the end: [in `.toml` files](#in-toml-files) and
[in `.http` files](#in-http-files).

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

The service and region can be left out when the host is one of AWS's own
(`abc.execute-api.eu-west-2.amazonaws.com`): Hermetic reads them from the
host name.

## In `.toml` files

A test has an `auth` table, with one of `bearer`, `basic`, `digest`,
`oauth2` and `aws` in it:

```toml
[[test]]
name = "My account"
url = "/me"
auth.digest = { username = "ada", password = "{{process.env.DIGEST_PASSWORD}}" }

[[test]]
name = "Orders"
url = "/orders"

[test.auth.oauth2]
grant_type = "client_credentials"
access_token_url = "https://auth.example.com/oauth/token"
client_id = "my-app"
client_secret = "{{process.env.CLIENT_SECRET}}"
scope = "read write"
```

| Write | Fields |
| --- | --- |
| `auth.bearer = "{{token}}"` | the token |
| `auth.basic = { ... }` | `username`, `password` |
| `auth.digest = { ... }` | `username`, `password` |
| `[test.auth.oauth2]` | the same names as Bruno's block above: `grant_type` (`client_credentials` if left out), `access_token_url`, `client_id`, `client_secret`, `scope`, `username`, `password`, `credentials_placement`, `token_placement`, `token_header_prefix`, and for signing in in the browser `authorization_url`, `callback_url`, `state` and `pkce = true` |
| `[test.auth.aws]` | `access_key_id`, `secret_access_key`, `session_token`, `service`, `region` |

In a collection, put the table in `hermetic.toml` or a `folder.toml`
(`[auth.oauth2]`, `[auth]` with `bearer = "..."`, and so on): every test
below uses it, unless the test has its own `auth` or its own
`Authorization` header.

Mistakes are caught when the file is loaded, before anything is sent: two
modes at once, a grant Hermetic doesn't know, a missing
`access_token_url`.

A file that uses `auth` in a test, or Digest, OAuth 2 or AWS in a
collection, needs Hermetic 1.1: say so on its first line with
`hermetic = "1.1"`, and an older Hermetic tells its user to update.

## In `.http` files

`.http` files have their own ways to write auth, and Hermetic reads them
as the editors do.

**Basic and Digest** (REST Client and JetBrains): the user name and
password after the scheme.

```http
GET {{host}}/me
Authorization: Digest ada {{password}}
```

**AWS Signature v4** (REST Client): the access key ID and the secret
access key, then what else is needed.

```http
GET https://abc123.execute-api.eu-west-2.amazonaws.com/prod/orders
Authorization: AWS {{accessKeyId}} {{secretAccessKey}} token:{{sessionToken}} region:eu-west-2 service:execute-api
```

`token:`, `region:` and `service:` are optional; the last two can be left
out for an AWS host.

**OAuth 2** (JetBrains): the settings live in an environment in
`http-client.env.json`, under `Security` and `Auth`, with a name of your
choosing. The request asks for the token by that name:

```json
{
  "local": {
    "host": "http://localhost:3000",
    "Security": {
      "Auth": {
        "my-app": {
          "Type": "OAuth2",
          "Grant Type": "Client Credentials",
          "Token URL": "https://auth.example.com/oauth/token",
          "Client ID": "my-app",
          "Client Secret": "{{client_secret}}",
          "Scope": "read write"
        }
      }
    }
  }
}
```

```http
GET {{host}}/orders
Authorization: Bearer {{$auth.token("my-app")}}
```

Run it with `--env local`. Keep the secret in
`http-client.private.env.json`, which stays out of git. Hermetic reads
`Grant Type` (`Client Credentials`, `Password` or `Authorization Code`),
`Token URL`, `Auth URL`, `Redirect URL`, `Client ID`, `Client Secret`,
`Scope`, `Username`, `Password`, `State`, `PKCE` and `Client Credentials`
(`in body`, or `basic`, which is what it means when left out). Values may
use the environment's own variables. `{{$auth.idToken("...")}}` and the
implicit and device grants aren't read yet.

A header that is already the finished thing, like
`Authorization: Digest username="ada", realm=...`, is sent as it is.
