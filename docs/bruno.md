# Bruno collections

Hermetic runs [Bruno](https://www.usebruno.com) collections as they are: no
import, no conversion. Both of Bruno's formats work: `.bru` files (a folder
with `bruno.json`) and OpenCollection YAML (a folder with
`opencollection.yml` and `.yml` requests). Point it at the collection
folder, a folder inside it, or one request file:

```sh
hermetic test my-api                        # the whole collection
hermetic test my-api --env Local            # with environments/Local.bru
hermetic test my-api/users                  # one folder
hermetic test "my-api/users/Get user.bru"   # one request
```

Running a folder or one request still uses everything above it: the
collection's and folders' headers, auth and variables.

## In the desktop app

The **Collections** screen opens a collection folder and shows it as
Bruno does: folders and requests in a tree, in run order, with each
request's method, the git branch, and an environment picker.

- Pick a request to open it with Bruno's tabs: **Params** (query
  parameters with on/off switches, kept in step with the URL, and `:path`
  parameters), **Body**, **Headers**, **Auth**, **Vars** (before the
  request, and from the response), **Assert**, **Script**, **Tests** and
  **Docs**.
- **Send** (Ctrl + Enter) sends it with everything it inherits. Values a
  response saves (`vars:post-response`) are used by the next requests you
  send, as in a run.
- **Save** (Ctrl + S) writes the request's file in place and changes
  only the parts you changed, so diffs in git stay small and Bruno reads
  it as before. A `.bru` file keeps the rest byte for byte. An
  OpenCollection `.yml` file is written the way Bruno writes YAML, keeping
  what the editor doesn't show (descriptions, settings, examples, typed
  variables); a file written by hand may get Bruno's spacing and quoting
  the first time, as it would when saved from Bruno.
- **+** on a folder makes a new request there, named and numbered as
  Bruno does; **▶** runs the folder (or the whole collection).

OpenCollection YAML collections work the same way, and **+** makes new
requests as `.yml` files there.

## What runs

| Bruno | In Hermetic |
| --- | --- |
| Requests: GET, POST, PUT, PATCH, DELETE, OPTIONS, HEAD and other methods; URLs with `{{variables}}` and `:path` parameters | Sent |
| Order | Requests by `seq`, then folders by their `folder.bru` (or `folder.yml`) `seq`, or by name |
| Headers in `collection.bru`, `folder.bru` and the request; `~` turns one off | Inherited and merged; the closest wins |
| Auth: none, inherit, Basic, Bearer, API key (header or query) | Sent |
| Bodies: JSON, text, XML, SPARQL, form URL-encoded, GraphQL (with variables) | Sent, with the right `Content-Type` |
| GraphQL requests | A response with `errors` fails; with a `ws://` URL, a subscription (see [below](#graphql-and-websocket)) |
| WebSocket requests (`type: ws`, or `type: websocket` in YAML) | Connected, their messages sent, the answers checked (see [below](#graphql-and-websocket)) |
| gRPC requests (`type: grpc`) | Called with their messages, by the `.proto` file or by asking the server; the answer checked as JSON (see [grpc.md](grpc.md#in-bruno-collections)) |
| Variables: collection, folder and request `vars:pre-request`, with `@number`, `@boolean` and `@object` types | Yes, the request's over the folder's over the collection's |
| Environments in `environments/*.bru` or `environments/*.yml` | `--env NAME`, or the picker in the app |
| `{{process.env.NAME}}`, and a `.env` file next to `bruno.json` | Read from the `.env` file, then the real environment |
| `assert` blocks: all 28 operators (`eq`, `neq`, `gt`, `in`, `contains`, `length`, `matches`, `between`, `isNumber`, `isEmpty`, …) | Checked in Rust, with Bruno's rules for reading values |
| `vars:post-response` like `token: res.body.token` | Saved for the requests after it |

Assertions and post-response variables can read `res.status`,
`res.body` with `.key`, `[0]`, `["key"]` and `.length` after it,
`res.headers.name` (or `res.headers["name"]`), `res("path")`,
`res.getStatus()`, `res.getBody()` and `res.getHeader("name")`.

## GraphQL and WebSocket

**A GraphQL request fails if the response has `errors`.** A GraphQL
server answers 200 even when a query fails, so without this rule a broken
query would pass. To test a failure on purpose, look at `errors` in an
assertion, a post-response variable or the request's script, and the rule
steps aside:

```
assert {
  res.body.errors[0].message: eq Not signed in
}
```

**A WebSocket request** connects, sends each of its messages in order,
waits for the answers, and closes:

```
meta {
  name: Join the lobby
  type: ws
  seq: 1
}

ws {
  url: ws://localhost:3000/chat
  body: ws
  auth: inherit
}

body:ws {
  name: message 1
  type: json
  content: '''
    { "join": "{{room}}" }
  '''
}

assert {
  res.status: eq 101
  res.body[0].type: eq welcome
}
```

What comes back is checked like any response: the status is 101, the
headers are the handshake's, and **the body is a JSON list of the
messages received**, so `res.body[0]` is the first. Headers, auth,
variables, assertions, scripts and tests work as for other requests.

Hermetic waits for **one answer for each message sent** (one, if the
request sends nothing), for up to 5 seconds. To change that:

- `receive: 3` in the `ws` block waits for three messages. This key is
  Hermetic's own. Bruno ignores it, and leaves it out if it saves the
  file.
- `timeout: 2000` in the `settings` block (Bruno's own setting, in
  milliseconds) waits for up to 2 seconds. `0` means the usual 5.

In OpenCollection YAML the same request is `type: websocket` with a
`websocket:` section; `receive` goes in that section and `timeout` under
`settings`.

**A GraphQL subscription** is a GraphQL request whose URL starts `ws://`
or `wss://`. Hermetic subscribes and waits for one result (or `receive:
N` in the request's `post` block, `timeout` as above). The body is a JSON
list of the results, each like an ordinary GraphQL response, so
`res.body[0].data` is the first. Both protocols servers use
(`graphql-transport-ws` and the older `graphql-ws`) work.

In the app, a WebSocket request opens with its URL, headers, auth,
checks and scripts to edit; its messages are kept as they are, so change
those in the file or in Bruno. A WebSocket request in a YAML collection
can be sent from the app but not saved from it yet.

## Not yet

**Scripts and JavaScript tests** run (`script:pre-request`,
`script:post-response`, `tests`, and post-response variables that are
JavaScript expressions), the collection's and folders' around each
request's own, sandboxed: see [scripts.md](scripts.md).

When it loads a collection, Hermetic lists the auth modes, bodies and
request kinds below that it can't run yet, and runs everything else:

- **Assertions** whose left side is JavaScript rather than `res.status`,
  `res.headers.NAME` or a `res.body` path: write them as a `test()`.
- **Auth**: OAuth 1, OAuth 2's browser grants, NTLM, WSSE and Akamai
  EdgeGrid. Basic, Bearer, API key, Digest, OAuth 2 (client credentials
  and password) and AWS Signature v4 are sent: see [auth.md](auth.md).
- **Bodies**: multipart forms and files.
- **gRPC**: Bruno's own gRPC scripts (`script:grpc:...`) are not run, and
  a conversation (each message sent after the last answer) can't be
  held. The rest runs: see [grpc.md](grpc.md#in-bruno-collections).
- Secret environment variables (`vars:secret`) live in the Bruno app, not
  in files: give them with `--var name=value`, or use
  `{{process.env.NAME}}` and a `.env` file that git ignores.
- Proxy and client-certificate settings in `bruno.json`.
- Editing folder and collection settings (`folder.bru`, `collection.bru`,
  `folder.yml`, `opencollection.yml`) in the app: edit them in a text
  editor or Bruno for now.

Hermetic's variable names follow Bruno's: letters, digits, `_`, `-` and `.`.

## Credit

Hermetic's `.bru` reader and writer, its OpenCollection YAML reader and
writer, and its assertions are ported from Bruno's source (MIT License); see
[THIRD_PARTY.md](../THIRD_PARTY.md).
