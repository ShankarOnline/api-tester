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
- **Save** (Ctrl + S) writes the `.bru` file in place and changes only
  the parts you changed: the rest of the file stays byte for byte as it
  was, so diffs in git stay small, and Bruno reads it as before.
- **+** on a folder makes a new request there, named and numbered as
  Bruno does; **▶** runs the folder (or the whole collection).

OpenCollection YAML collections open, send and run the same way, but are
read-only in the app for now: saving YAML comes next.

## What runs

| Bruno | In Hermetic |
| --- | --- |
| Requests: GET, POST, PUT, PATCH, DELETE, OPTIONS, HEAD and other methods; URLs with `{{variables}}` and `:path` parameters | Sent |
| Order | Requests by `seq`, then folders by their `folder.bru` (or `folder.yml`) `seq`, or by name |
| Headers in `collection.bru`, `folder.bru` and the request; `~` turns one off | Inherited and merged; the closest wins |
| Auth: none, inherit, Basic, Bearer, API key (header or query) | Sent |
| Bodies: JSON, text, XML, SPARQL, form URL-encoded, GraphQL (with variables) | Sent, with the right `Content-Type` |
| Variables: collection, folder and request `vars:pre-request`, with `@number`, `@boolean` and `@object` types | Yes, the request's over the folder's over the collection's |
| Environments in `environments/*.bru` or `environments/*.yml` | `--env NAME`, or the picker in the app |
| `{{process.env.NAME}}`, and a `.env` file next to `bruno.json` | Read from the `.env` file, then the real environment |
| `assert` blocks: all 28 operators (`eq`, `neq`, `gt`, `in`, `contains`, `length`, `matches`, `between`, `isNumber`, `isEmpty`, …) | Checked in Rust, with Bruno's rules for reading values |
| `vars:post-response` like `token: res.body.token` | Saved for the requests after it |

Assertions and post-response variables can read `res.status`,
`res.body` with `.key`, `[0]`, `["key"]` and `.length` after it,
`res.headers.name` (or `res.headers["name"]`), `res("path")`,
`res.getStatus()`, `res.getBody()` and `res.getHeader("name")`.

## Not yet

When it loads a collection, Hermetic lists the scripts, auth modes, bodies
and request kinds below that it can't run yet, and runs everything else:

- **Scripts and JavaScript tests** (`script:pre-request`,
  `script:post-response`, `tests`, and assertions or variables that are
  JavaScript expressions): they come with scripts in v0.4. A request that
  needs a variable only a script would set is skipped, saying which.
- **Auth**: OAuth 1 and 2, Digest, NTLM, AWS Signature, WSSE, Akamai
  EdgeGrid.
- **Bodies**: multipart forms and files.
- **gRPC and WebSocket requests** are skipped.
- Secret environment variables (`vars:secret`) live in the Bruno app, not
  in files: give them with `--var name=value`, or use
  `{{process.env.NAME}}` and a `.env` file that git ignores.
- Proxy and client-certificate settings in `bruno.json`.
- Saving OpenCollection YAML from the app (it opens, sends and runs).

Hermetic's variable names follow Bruno's: letters, digits, `_`, `-` and `.`.

## Credit

Hermetic's `.bru` reader and writer, its OpenCollection YAML reader and
its assertions are ported from Bruno's source (MIT License); see
[THIRD_PARTY.md](../THIRD_PARTY.md).
