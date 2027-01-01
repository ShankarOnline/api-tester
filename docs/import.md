# Importing from Postman and OpenAPI

`hermetic import` turns a Postman collection or an OpenAPI description
into a Bruno collection: a folder of `.bru` files that Hermetic runs and
edits, and that Bruno opens too.

```sh
hermetic import "Shop.postman_collection.json" --to shop/
hermetic import Shop.postman_collection.json Local.postman_environment.json --to shop/
hermetic import openapi.yaml --to petstore/
hermetic import Staging.postman_environment.json --to shop/   # add an environment later
```

`--to` names a new (or empty) folder. In the desktop app, **Import…** on the
Collections screen does the same: pick the file, then where to put it, and
the collection gets a folder of its own, named after it, and opens.

What couldn't come over is listed when the import finishes.

## Postman

Collections exported as v2.1 or v2.0 (and Postman API exports, which wrap
the collection in `{"collection": ...}`):

- **Folders** become folders, with `folder.bru` holding their auth,
  scripts and description.
- **Requests**: method, URL, query parameters (switched-off ones stay,
  switched off), path variables (`:id`), headers, and descriptions as
  docs.
- **Bodies**: raw (JSON, XML, text), `x-www-form-urlencoded`, form-data
  (text fields; file fields are listed as not imported), and GraphQL with
  its variables.
- **Auth** on the collection, a folder or a request: Bearer, Basic, API
  key, Digest, AWS Signature and OAuth 2 (client credentials and password
  grants run; others are imported and listed).
- **Scripts**: pre-request scripts and tests are kept as they are. Hermetic
  runs `pm.*` scripts itself ([scripts.md](scripts.md)), so they don't need
  translating.
- **Collection variables** become the collection's variables.
- **Environments** (`.postman_environment.json`, given alongside the
  collection or on their own later) become `environments/NAME.bru`.

## OpenAPI

OpenAPI 3.0 and 3.1, JSON or YAML. (Swagger 2.0: convert it first, for
example with `npx swagger2openapi`.)

- **A request per operation**, named from its summary (or operationId),
  in a folder per tag, with the tag's description as the folder's docs.
- **The server** becomes `{{baseUrl}}`: the first server in the
  collection's variables, and an environment per server when there are
  several (server variables filled in from their defaults).
- **Parameters**: path parameters as `:name`, query parameters (required
  ones switched on) and headers, with their example, default or first
  enum value.
- **Request bodies** from the body's example, or one made from its schema
  (examples and defaults where given; types and formats otherwise). JSON,
  form and multipart bodies are filled in; XML and text get their example.
- **Security**: HTTP Bearer, Basic and Digest, API keys in a header or the
  query, and OAuth 2 client credentials and password flows, with
  placeholders for the secrets (`{{token}}`, `{{apiKey}}`,
  `{{clientSecret}}`...) to set in an environment or with `--var`. Security
  for the whole API goes on the collection; an operation's own (or `[]`
  for none) on its request.
- Deprecated operations say so in their docs.

`$ref`s within the file are followed; paths in other files are listed as
not imported.

## After importing

```sh
hermetic test shop/ --env Local
```

The collection is yours: edit it in the app, in Bruno, or in a text
editor, and commit it.
