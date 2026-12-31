# Bruno collections

Hermetic runs [Bruno](https://www.usebruno.com) collections as they are: no
import, no conversion. Point it at the collection folder (the one with
`bruno.json`), a folder inside it, or one `.bru` file:

```sh
hermetic test my-api                        # the whole collection
hermetic test my-api --env Local            # with environments/Local.bru
hermetic test my-api/users                  # one folder
hermetic test "my-api/users/Get user.bru"   # one request
```

Running a folder or one request still uses everything above it: the
collection's and folders' headers, auth and variables.

## What runs

| Bruno | In Hermetic |
| --- | --- |
| Requests: GET, POST, PUT, PATCH, DELETE, OPTIONS, HEAD and other methods; URLs with `{{variables}}` and `:path` parameters | Sent |
| Order | Requests by `seq`, then folders by their `folder.bru` `seq` (or by name) |
| Headers in `collection.bru`, `folder.bru` and the request; `~` turns one off | Inherited and merged; the closest wins |
| Auth: none, inherit, Basic, Bearer, API key (header or query) | Sent |
| Bodies: JSON, text, XML, SPARQL, form URL-encoded, GraphQL (with variables) | Sent, with the right `Content-Type` |
| Variables: collection, folder and request `vars:pre-request`, with `@number`, `@boolean` and `@object` types | Yes, the request's over the folder's over the collection's |
| Environments in `environments/*.bru` | `--env NAME`, or the picker in the app |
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
- Opening a collection in the desktop app and saving `.bru` files from the
  editor, and OpenCollection YAML collections, are next.

Hermetic's variable names follow Bruno's: letters, digits, `_`, `-` and `.`.

## Credit

Hermetic's `.bru` reader and writer and its assertions are ported from
Bruno's source (MIT License); see [THIRD_PARTY.md](../THIRD_PARTY.md).
