# API docs from your tests

Most APIs have tests before they have docs. `hermetic docs` runs your
tests and writes an OpenAPI 3.1 description of the API from what they
sent and got back, the way FastAPI or Swagger would describe it from the
code:

```sh
hermetic docs collection/ --env local
hermetic docs tests/*.toml --out docs/openapi.yaml --html docs/api.html
```

It takes the same files and options as `hermetic test` (`--env`, `--var`,
`--timeout`, `--dev`), prints the results the same way, then writes:

- **`openapi.yaml`** (or the file `--out` names; `.json` writes JSON).
  Commit it, and review changes to it like code.
- **`.hermetic/openapi.yaml`** beside it: what Hermetic generated this
  time, so the next run can tell your edits from its own. Commit it too.
- **An HTML page**, with `--html FILE`: the docs shown with
  [Redoc](https://github.com/Redocly/redoc), in one file to open in a
  browser or put on any web server. It loads Redoc from its CDN, so it
  needs the internet to open.

`--title` names the API; otherwise the collection's name is used.

`--uml DIR` also draws the API as diagrams (a sequence diagram, a class
diagram and an overview) into that folder, from the same run. See
[Diagrams of your API](uml.md).

## What it works out

- **Paths and their parameters.** A part of the URL written as a variable
  (`{{host}}/users/{{user_id}}`) or a Bruno path parameter (`/users/:id`)
  becomes `/users/{user_id}`. A number or UUID in a URL written out in full
  becomes one too, named after what comes before it: `/users/42` is
  `/users/{user_id}`.
- **The server**: what `{{host}}` or `base_url` stood for, like
  `http://localhost:3000/api`.
- **Query and header parameters**, with their types (integer, number,
  boolean, string), an example, and whether every request had them.
  Headers every client sends (Accept, Content-Type, User-Agent...) are
  left out.
- **Request and response bodies**: a JSON Schema for each, merged across
  every response with that status. A field missing from some responses
  isn't `required`; one that was sometimes `null` is `["string", "null"]`.
  Strings that are all dates, date-times, UUIDs, URLs or email addresses
  get that `format`. The first body of each is its example (up to 4 KB).
- **Status codes**, each with its own schema.
- **Auth**: Bearer, Basic and Digest from Authorization headers, and API
  keys from headers or query parameters like `X-API-Key` or `api_key`,
  as security schemes. Their values are never written, and neither are
  those of parameters and body fields whose names sound secret (password,
  token, secret, session, cookie...): examples show `<redacted>`. Look over
  the file before you commit it all the same, as you would code.
- **Webhooks**: a test that waits for a webhook
  ([test-files.md](test-files.md#webhooks-in-a-test)) adds it under `webhooks`, with the body that
  arrived.
- **Tags** from the collection's folders (or the first part of the path),
  and each operation's summary and `operationId` from the test's name.

Every response counts, a test that failed included: a 404 is part of the
API too.

## Editing the file

Write descriptions, rename things, add what tests don't show: the next
`hermetic docs` keeps it. It merges as git does, with the last generated
copy (`.hermetic/openapi.yaml`) as the common base:

- a value you changed is kept;
- a value you didn't touch follows the API (a field that became an
  integer, a new status code, a new endpoint);
- an endpoint the tests no longer call goes, unless you edited it.

Parameters merge one by one, by name. Where you and the API both changed
the same value, yours wins.

Without the base copy (say it wasn't committed), everything in the file
is kept and only what's new is added.

## Publishing

The file is plain OpenAPI 3.1, so any tool that reads OpenAPI can publish
it:

- **One HTML page**: `--html`, or [Redocly CLI](https://redocly.com/docs/cli/)
  (`redocly build-docs openapi.yaml`), which also inlines Redoc so the page
  works offline.
- **A Docusaurus site**: the
  [docusaurus-plugin-openapi-docs](https://github.com/PaloAltoNetworks/docusaurus-openapi-docs)
  plugin makes a page per operation from `openapi.yaml`.
- Swagger UI, Scalar, Stoplight, Postman and Bruno all read it too.

To check it, `redocly lint openapi.yaml`.
