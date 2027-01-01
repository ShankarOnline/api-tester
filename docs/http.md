# `.http` files

Hermetic runs the `.http` (and `.rest`) files that VS Code's
[REST Client](https://github.com/Huachao/vscode-restclient), JetBrains IDEs
and Visual Studio send requests from. There's no import: the file stays
the one your editor uses.

```sh
hermetic test api.http --env local
```

Each request in the file is sent in order. A request passes when a
response comes back and its checks (below) pass.

```http
@base = {{host}}/api

### Log in
# @name login
# @assert res.status eq 200
POST {{base}}/login
Content-Type: application/json

{"user": "ada", "password": "{{$dotenv PASSWORD}}"}

### Who am I
# @assert res.body.name eq ada
GET {{base}}/me
Authorization: Bearer {{login.response.body.$.token}}
```

## What's read

- **Requests**, separated by lines starting `###`: the method (GET if
  there's none), the URL, headers, a blank line and the body. `HTTP/1.1`
  at the end of the request line is dropped, query lines starting `?` or
  `&` (or indented) are added to the URL, and a path with a `Host` header
  becomes a full URL.
- **Names**: `# @name login`, else the text after `###` (as JetBrains
  shows it), else the method and URL.
- **Comments**: lines starting `#` or `//`, anywhere in a request.
- **Bodies** as written, or from a file: `< ./body.json` (relative to the
  `.http` file). Form bodies (`application/x-www-form-urlencoded`) can be
  split over lines starting `&`. GraphQL requests (`X-Request-Type:
  GraphQL`) send the query and, after a blank line, its variables.
- **Auth**: `Authorization: Basic user password` and `Digest user
  password`, REST Client's `AWS id secret region:.. service:..`, and
  JetBrains' OAuth 2 settings with `{{$auth.token("name")}}`. See
  [auth.md](auth.md#in-http-files).
- **WebSocket and GraphQL requests**, as JetBrains writes them:
  `WEBSOCKET ws://...` and `GRAPHQL url`. See
  [below](#websocket-and-graphql).
- **gRPC requests**, as JetBrains writes them:
  `GRPC host:port/package.Service/Method`. See
  [grpc.md](grpc.md#in-http-files).
- **`curl` commands** instead of a request line.
- **File variables**: `@name = value` lines, used as `{{name}}`, or
  `{{%name}}` for the value URL-encoded. A value may use other variables,
  and may be a whole header line.
- **Request chaining**: `{{login.response.body.$.token}}` is the `token`
  in the response of the request named `login` (JSONPath with keys and
  indexes, like `$.items[0].id`); `{{login.response.body.*}}` is the whole
  body and `{{login.response.headers.Location}}` a header. The named
  request has to come first in the file. If it fails, the requests that
  need its values are skipped.
- **Generated values**, new each time they're used:

  | Write | For |
  | --- | --- |
  | `{{$guid}}`, `{{$uuid}}`, `{{$random.uuid}}` | a random UUID |
  | `{{$timestamp}}`, `{{$timestamp -1 d}}` | Unix time in seconds, now or moved by an offset (`y Q M w d h m s ms`) |
  | `{{$isoTimestamp}}` | now, like `2027-01-01T09:30:00.000Z` |
  | `{{$datetime iso8601}}`, `{{$datetime rfc1123}}`, `{{$datetime "YYYY-MM-DD" 1 d}}` | now in a format (Day.js tokens), with an optional offset; in UTC |
  | `{{$randomInt 1 100}}`, `{{$random.integer(1, 100)}}`, `{{$randomInt}}` | a whole number from the first up to (not including) the second; 0 to 1000 if none are given |
  | `{{$processEnv NAME}}`, `{{$processEnv %NAME}}` | an environment variable (URL-encoded with `%`), empty if it's not set |
  | `{{$dotenv NAME}}` | a value from the `.env` file in the folder (or the nearest folder above) |

## Environments

`--env NAME` picks an environment from either tool's files, the nearest
one in the `.http` file's folder or a folder above it (up to the top of
the git repository):

- `http-client.env.json` and `http-client.private.env.json` (JetBrains,
  Visual Studio). Keep secrets in the private one and out of git.
- `rest-client.environmentVariables` in `.vscode/settings.json` (REST
  Client). Its `$shared` values are used in every environment and with
  none, and an environment's values may use `{{$shared name}}`,
  `{{$processEnv NAME}}` and `{{$dotenv NAME}}`.

File variables win over environment values, as in REST Client.

## Checks

The `.http` format has no checks of its own: JetBrains writes them in
JavaScript, in a response handler (`> {% client.test(...) %}`), which
Hermetic runs (see [scripts.md](scripts.md)). Hermetic also reads Bruno's
assertions from comments above the request line, which the other tools
skip:

```http
# @assert res.status eq 201
# @assert res.body.id isNumber
# @assert res.headers.content-type contains json
POST {{base}}/users
```

Each is an expression, an operator and (for most operators) a value. See
the operators in [docs/bruno.md](bruno.md).

## WebSocket and GraphQL

A **GraphQL** request is `GRAPHQL url` (JetBrains), or a POST with the
header `X-Request-Type: GraphQL` (REST Client). The body is the query
and, after a blank line, its variables as JSON:

```http
GRAPHQL {{host}}/graphql

query User($id: ID!) {
  user(id: $id) { name }
}

{"id": "{{user_id}}"}
```

A GraphQL server answers 200 even when a query fails, with the reasons
under `errors`. So the request **fails if the response has `errors`**,
unless one of its checks (an `# @assert`, or its response handler) looks
at `errors` itself.

A **WebSocket** request is `WEBSOCKET ws://...` (JetBrains). The body is
the messages to send, with a line of `===` between them:

```http
# @assert res.status eq 101
# @assert res.body[0].type eq welcome
WEBSOCKET ws://localhost:3000/chat
Authorization: Bearer {{token}}

{ "join": "lobby" }
=== wait-for-server
hello
```

Hermetic connects, sends the messages in order, waits for the answers,
and closes. What comes back is checked like any response: the status is
101, and **the body is a JSON list of the messages received**, so
`res.body[0]` is the first.

It waits for one answer for each message sent (or for each `===
wait-for-server` line, if there are more of those), for up to 5 seconds.
Two comments above the request line change that, and the editors read
them as plain comments:

```http
# @receive 3
# @wait_ms 2000
```

A `GRAPHQL` request to a `ws://` URL is a **subscription**: Hermetic
subscribes and waits for one result (or `# @receive N`). The body is a
JSON list of the results, each like an ordinary GraphQL response, so
`res.body[0].data` is the first.

## In the desktop app

On the **Collections** screen, **Open…** a folder of `.http` files: each
file shows as a folder of its requests, in the file's order, with the
environments from either tool to pick from.

- Pick a request to open it with Bruno's tabs. **Send** (Ctrl + Enter)
  sends it; a named request's response values are used by the requests you
  send after it, as `{{name.response.body.$.path}}`.
- **Save** (Ctrl + S) rewrites only the parts of that request you changed
  (its request line, headers, body, the comments above it, or a JetBrains
  script); the rest of the file stays as it was. How the tabs map onto the
  file:

  | Tab | In the file |
  | --- | --- |
  | Params | the URL's query string |
  | Headers | header lines; one switched off is commented out: `# X-Debug: 1` |
  | Auth | an `Authorization` header: `Bearer ...`, `Basic user password`, `Digest user password` or `AWS id secret region:.. service:..` (OAuth 2 settings stay in `http-client.env.json`) |
  | Body | the body; its mode comes from `Content-Type` (and `X-Request-Type: GraphQL`), and changing the mode sets that header |
  | Assert | `# @assert` lines (`# @assert-off` for one switched off) |
  | Script | JetBrains' `< {% %}` (before) and `> {% %}` (after) scripts |
  | Docs | the plain comment lines just above the request |
  | name | `# @name` if the request has one, else the text after `###` |

- **+** on a file adds a request at its end; **+** on a folder makes a new
  `.http` file with one request. **▶** runs a file or a whole folder.

A body line that the file would read as something else (starting with
`#`, `//` or `###`) isn't saved: Hermetic says so instead. The **Tests**
screen also adds and runs `.http` files.

## Not yet

- `# @prompt`: give the value with `--var name=value` instead.
- `# @no-redirect`: redirects are still followed.
- Binary files in bodies (like images in a multipart upload).
- Reading values from the request itself (`{{login.request.body...}}`),
  XPath, and JSONPath filters like `$..id` or `[?(@.x)]`.
- `{{$localDatetime}}`, the Azure AD and OIDC token variables, and
  `{{$auth.idToken(...)}}`.
- REST Client's `rest-client.defaultHeaders` setting.
