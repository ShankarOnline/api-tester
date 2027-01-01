# Test files

A Hermetic test file is a TOML file: some variables, optional environments,
and a list of requests with what to expect back. Run it with

```sh
hermetic test api/users.toml               # [vars] only
hermetic test api/*.toml --env staging     # with an environment
hermetic test api/users.toml --var token=abc
```

or open it in the desktop app (**Tests → Add files… → Edit**). The app's
editor reads and writes the same file, keeping your comments and layout.

Working examples are in [`samples/`](../samples/).

## A whole file

```toml
# Users API

[vars]
base_url = "https://api.example.com"
token = "dev-token"

[env.local]
base_url = "http://localhost:3000"

[env.staging]
base_url = "https://staging.example.com"

[[test]]
name = "Create user"
method = "POST"
url = "/users"
headers = { Authorization = "Bearer {{token}}" }
json = { name = "Ada", role = "admin" }
save = { user_id = "/id" }

[test.expect]
status = 201
json = { "/name" = "Ada" }

[[test]]
name = "Get user"
url = "/users/{{user_id}}"
query = { fields = "name,role" }

[test.expect]
status = 200
headers = { content-type = "application/json" }
body_contains = "Ada"
```

A file may start with the version of Hermetic it needs, `hermetic = "1.2"`:
an older Hermetic then says so instead of failing on a key it doesn't
know. Files written for 1.0 keep working
([What stays the same](stability.md)).

Tests run in order, top to bottom. A test that fails doesn't stop the
others, but values it would have saved are not set, so tests that need
them are reported as skipped.

## Variables

Write `{{name}}` in a URL, query value, header, body or JSON value. Values
come from, in order (later ones win):

1. `[vars]` in the file;
2. the chosen environment, `[env.NAME]` (`--env NAME`, or the picker in the
   app);
3. `--var name=value` on the command line;
4. values saved by earlier tests in the same run (`save`).

In a `json` body, a string that is exactly `"{{name}}"` keeps the variable's
type, so a saved number stays a number.

Every `{{name}}` is checked when the file is loaded, before any request is
sent: a misspelt name is reported with the test it is in.

## Environments and `base_url`

Each `[env.NAME]` table holds variables that replace `[vars]` for that run;
usually it sets its own `base_url`. Names may use letters, digits, `_` and
`-`.

A `url` that starts with `/` is added to `{{base_url}}`, so `url = "/users"`
with `--env local` sends to `http://localhost:3000/users`. Full URLs
(`https://…`, `{{catcher}}/…`) are sent as they are.

Running a folder of files with `--env NAME` is allowed when some files have
no environments: they just use their `[vars]`. A file that has environments,
but not `NAME`, is an error.

## A test

| Key | What it does |
| --- | --- |
| `name` | Shown in results. Required. |
| `method` | `GET` if left out. Any case. |
| `url` | A full URL, or a path added to `{{base_url}}`. Required. |
| `query` | Table of query parameters, encoded and added to the URL. |
| `headers` | Table of request headers. |
| `auth` | How the request signs in: `auth.bearer`, `auth.basic`, `auth.digest`, `auth.oauth2` or `auth.aws` (see [auth.md](auth.md#in-toml-files)). Needs Hermetic 1.1. |
| `body` | A raw request body (text). |
| `json` | A request body as JSON; also sets `Content-Type: application/json`. Use `body` or `json`, not both. |
| `graphql` | A GraphQL query or mutation: sent with POST as `{"query", "variables"}` (see [GraphQL](#graphql)). Use it instead of `body` or `json`. |
| `variables` | Table of the variables for `graphql`. |
| `send`, `receive`, `wait_ms` | For a [WebSocket](#websocket) test: the messages to send, how many to wait for (1), and for how long (5000 ms). |
| `grpc`, `proto` | For a gRPC test: the method to call (`package.Service/Method`) and the service's `.proto` file. The message is `json`. See [grpc.md](grpc.md). Needs Hermetic 1.1. |
| `save` | Table of `variable = "/json/pointer"` (or a JSONPath, `"$.items[0].id"`): values taken from the response for later tests. Saved only when the test passes. |
| `replay` | Send a recorded webhook fixture (see below) instead of `body`/`json`. |
| `sign` | Sign the request body: `{ scheme = "stripe", secret_env = "STRIPE_SECRET" }`. |
| `[test.expect]` | What the response must look like. |
| `[test.webhook]` | A webhook the app must send after the request. |

### `[test.expect]`

Anything left out is not checked.

| Key | Check |
| --- | --- |
| `status` | The exact status code, 100–599. |
| `headers` | Table of header name → exact value (names not case-sensitive). |
| `body_contains` | The body contains this text. |
| `json` | Table of JSON Pointer or JSONPath → expected value, like `{ "/user/id" = 42, "/ok" = true }`. |

JSON Pointers ([RFC 6901](https://www.rfc-editor.org/rfc/rfc6901)) start
with `/` and name keys and array indexes: `/items/0/id`.

A key that starts with `$` is a JSONPath
([RFC 9535](https://www.rfc-editor.org/rfc/rfc9535)), for when the place
isn't fixed:

```toml
expect.json = { "$.items[?(@.sku == 'tea')].price" = [450], "$.items[*].id" = [1, 2, 3] }
save = { first_id = "$.items[0].id" }
```

A path that names one place (`$.items[0].id`) gives that value; one with
a wildcard, filter, slice or `..` gives the list of matches, even when
one matched.

## GraphQL

```toml
[[test]]
name = "first three users"
url = "/graphql"
graphql = """
query Users($n: Int) {
  users(first: $n) { id name }
}
"""
variables = { n = 3 }
expect.json = { "$.data.users[*].id" = [1, 2, 3] }
save = { first_user = "/data/users/0/id" }
```

The method is POST unless you set one. A GraphQL server answers 200 even
when a query fails, with the reasons under `errors`: so a `graphql` test
**fails if the response has `errors`**, without you asking. To test a
failure on purpose, check `errors` yourself and that rule steps aside:

```toml
expect.json = { "/errors/0/message" = "Not signed in" }
```

The same rule holds for GraphQL requests in Bruno, OpenCollection and
`.http` files: see [bruno.md](bruno.md#graphql-and-websocket) and
[http.md](http.md#websocket-and-graphql).

### Subscriptions

A `graphql` test whose URL starts `ws://` or `wss://` is a subscription.
Hermetic connects, subscribes, waits for `receive` results (1 if left
out) for up to `wait_ms` (5000), and stops:

```toml
[[test]]
name = "price changes"
url = "ws://localhost:3000/graphql"
graphql = "subscription($sku: String) { price(sku: $sku) { pence } }"
variables = { sku = "tea" }
receive = 2
expect.json = { "/0/data/price/pence" = 450, "$[1].data.price.pence" = 475 }
```

The body is a JSON list of the results, each shaped like an ordinary
GraphQL response (`{"data": ...}`), so `/0/data/...` is in the first
one. The test fails if the subscription ends before `receive` results
have come, or if the server sends an error (it is the last thing in the
list, as `{"errors": [...]}`), unless the test checks `errors` itself.

Hermetic speaks both protocols servers use for this,
`graphql-transport-ws` and the older `graphql-ws`, and takes the one the
server picks. Subscriptions need Hermetic 1.1.

## WebSocket

A test whose URL starts `ws://` or `wss://` connects, sends its messages
in order, waits for the answers, and closes:

```toml
[[test]]
name = "join the lobby"
url = "ws://localhost:3000/chat"
headers = { Authorization = "Bearer {{token}}" }
send = ["hello", { join = "{{room}}" }]   # text as it is; a table as JSON
receive = 2                               # messages to wait for (1 if left out)
wait_ms = 2000                            # for this long (5000 if left out)
expect.status = 101
expect.json = { "/0/type" = "welcome", "$[1].room" = "lobby" }
save = { session = "/0/session" }
```

What comes back is checked like any response. The status is 101
(Switching Protocols), the headers are the handshake's, and **the body is
a JSON list of the messages received**: each as JSON if it is JSON, and as
text otherwise. So `/0/type` is the first message's `type`, and
`body_contains`, `save` and scripts work as usual.

The test fails if the server can't be reached, closes before `receive`
messages have come, or takes longer than `wait_ms`.

WebSocket requests in Bruno, OpenCollection and `.http` files run the
same way: see [bruno.md](bruno.md#graphql-and-websocket) and
[http.md](http.md#websocket-and-graphql).

## gRPC

A test with a `grpc` key calls a gRPC method. The message is written as
JSON, and so is the answer:

```toml
[[test]]
name = "say hello"
url = "grpc://localhost:50051"
grpc = "helloworld.Greeter/SayHello"
proto = "protos/helloworld.proto"
json = { name = "Ada" }
expect.json = { "/message" = "Hello Ada" }
```

Streams, calls with no `.proto` file, failed calls, and gRPC in Bruno
collections and `.http` files are in [grpc.md](grpc.md).

## Scripts

A test can run JavaScript before its request and after its response:

```toml
[[test]]
name = "Create user"
method = "POST"
url = "/users"
json = { name = "Ada" }

[test.script]
pre = '''
req.setHeader("X-Request-Id", "run-" + Date.now());
'''
post = '''
test("made a user", () => expect(res.body.id).to.be.a("number"));
bru.setVar("user_id", res.body.id);
'''
```

Scripts use Bruno's `bru`, `req`, `res`, `test` and `expect`, Postman's
`pm`, or the JetBrains `client`, and run sandboxed. See
[scripts.md](scripts.md).

## Webhooks in a test

When any test has a `[test.webhook]` table, Hermetic starts a webhook
catcher for the file. Its address is `{{catcher}}`: give it to your app as
the webhook URL. After the test's request, Hermetic waits for a webhook that
matches and checks it like a response.

```toml
[[test]]
name = "payment succeeds"
method = "POST"
url = "/payments"
json = { amount = 2500, webhook_url = "{{catcher}}/hooks/payments" }

[test.webhook]
method = "POST"            # any method if left out
path = "/hooks/payments"   # any path if left out
within = 5                 # seconds to wait (default 10)
json = { "/type" = "payment.succeeded" }
signature = { scheme = "stripe", secret_env = "STRIPE_WEBHOOK_SECRET" }
```

`[test.webhook]` takes the same `headers`, `body_contains` and `json` checks
as `[test.expect]`, plus `signature`. Only a webhook that arrives after the
test's request starts counts, so a leftover from an earlier test can't make
a later one pass.

The catcher listens on `127.0.0.1` on a free port. To choose:

```toml
[catcher]
port = 7878
host = "0.0.0.0"   # for an app in a container or on another machine
```

## Signatures

`sign` (on a test) signs its request; `signature` (in `[test.webhook]`)
checks a webhook's signature. Both take a `scheme` and either `secret` or
`secret_env`:

| Scheme | Header |
| --- | --- |
| `stripe` | `Stripe-Signature: t=<time>,v1=<hex>` over `<time>.<body>` |
| `github` | `X-Hub-Signature-256: sha256=<hex>` |
| `shopify` | `X-Shopify-Hmac-Sha256: <base64>` |

Prefer `secret_env = "VAR"`: the secret is read from an environment
variable, so it is never written in a file or committed to git.

## Recording and replaying webhooks

```sh
hermetic catch --port 7878 --record fixtures/
```

saves each webhook that arrives as a fixture file. A test then sends one
again, with its method, headers and exact body, to your handler:

```toml
[[test]]
name = "handler accepts a recorded payment webhook"
replay = "fixtures/001-post-hooks-payments.toml"   # relative to this file
url = "{{app}}/webhooks/payments"
sign = { scheme = "stripe", secret_env = "STRIPE_WEBHOOK_SECRET" }   # re-sign it
expect.status = 200
```

A replayed body is sent exactly as recorded: placeholders in it are not
filled in, as that would break signatures. `headers` on the test are added
to the recorded ones, or replace one of the same name.

## curl

In the desktop app, the **curl** button in the request list turns a pasted
curl command into a request (method, URL, query, headers, body; `-u` becomes
a Basic `Authorization` header). The **</>** button next to Send copies the
selected request, with variables filled in, as a curl command.

Not supported yet: file uploads (`-F`, `-T`) and bodies read from files
(`-d @file`). Hermetic says so instead of guessing.

## Collections: a folder of test files

A folder with a `hermetic.toml` in it is a **collection**: every test file
in it and its subfolders can use what `hermetic.toml` sets, and a
`folder.toml` in any subfolder adds to it for the files below.

```
shop-api/
  hermetic.toml        # the collection's name, variables, environments, headers, auth
  health.toml
  users/
    folder.toml        # more for the files in users/
    users.toml
```

```toml
# hermetic.toml
name = "Shop API"

[vars]
base_url = "http://localhost:3000"

[env.staging]
base_url = "https://staging.example.com"

[headers]              # sent by every test below
X-App = "hermetic"

[auth]                 # for every test that doesn't have its own
bearer = "{{token}}"   # or: basic = { username = "ada", password = "{{password}}" }
```

`[auth]` also takes Digest, OAuth 2 and AWS Signature, as `[auth.digest]`,
`[auth.oauth2]` and `[auth.aws]`: see [auth.md](auth.md#in-toml-files).

`folder.toml` takes the same tables, without `name`. What's nearer wins: a
test's own header over its folder's, a file's own `[vars]` and `[env.NAME]`
values over its folder's, and a folder's over the collection's. A test that
has its own `auth` (or sends its own `Authorization` header) keeps it.

`hermetic test shop-api` runs every test file in the collection, a folder's
own files first, then its subfolders, with each test named after its file
(`users/users.toml / Create`). `hermetic test shop-api/users` runs one
folder; `--env staging` picks an environment set anywhere above.

In the desktop app, the **Collections** screen opens a collection as a tree:
each test file is a folder of its tests, edited with Bruno's request tabs
(Params, Body, Headers, Auth, Vars for saved values, Assert) and saved back
changing only what was edited. The ⚙ button on the collection or a folder
edits its `hermetic.toml` or `folder.toml`: headers, variables, auth and
environments.
