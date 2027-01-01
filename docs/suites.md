# Suites, data files, recorded responses and mocks

Four things for runs that are the same every time, and for working when
the API isn't there.

## Suites

A suite file names what to run, in order, and how. Its name ends in
`.suite.toml`:

```toml
[suite]
name = "Smoke"
run = ["collection/users", "collection/orders", "checks.toml"]
env = "staging"
bail = true                       # stop at the first failure
iterations = 2                    # run it all twice
data = "data/users.csv"           # or .json: one run per row
cassette = "cassettes/smoke.json" # recorded responses (below)
contract = "openapi.yaml"         # check responses (see ci.md)
vars = { region = "eu" }
```

```sh
hermetic test smoke.suite.toml --report smoke.html
```

Paths are relative to the suite file. Options on the command line win over
the file's, so `hermetic test smoke.suite.toml --env local` runs the same
suite somewhere else.

The same options work without a suite file:

- **`--bail`** stops at the first test that fails.
- **`--iterations N`** runs everything N times.
- **`--data FILE`** runs everything once per row of a data file.

In the app, a folder's **Run** panel has the same options: *Stop at the
first failure*, *Times* and *Data file*, remembered for each collection.

## Data files

A CSV file with a header row, or a JSON array of objects. Each row's
values are variables for one run through, as in Postman's and Bruno's
runners:

```csv
user,plan
ada,pro
bob,free
```

```toml
[[test]]
name = "{{user}} sees the {{plan}} plan"
url = "{{base_url}}/users/{{user}}"
expect.json = { "/plan" = "{{plan}}" }
```

A row's values win over the environment's; `--var` wins over both. Test
names show them filled in, so the runs are told apart. With
`--iterations` as well, rows are used in turn.

## Recorded responses (cassettes)

```sh
hermetic test api/ --cassette cassettes/api.json
```

The first time, when the file doesn't exist, Hermetic calls the API and
records every request and response into it. After that it plays them back
and calls nothing: tests run offline, in a second, with the same answers
every time, in CI too. Commit the file with the tests. `--record` records
it again from the real API.

- A request is matched by its method, path, query and body, not its host,
  so a recording made against staging plays whatever `base_url` is. A
  request whose query or body holds a timestamp or random id is matched by
  its method and path.
- A request the cassette lacks fails its test, saying so: record again.
- **Webhooks** the app sent during the recording are kept with the request
  that caused them. When it plays, Hermetic sends each one to the
  catcher again, so webhook tests pass offline too (signatures included).
- OAuth 2 doesn't fetch a token while playing.
- Secret headers aren't kept. Secret-looking query parameters and JSON
  fields (`password`, `token`, `api_key`…) in requests show as
  `(hidden)` or `<redacted>`. **Responses are kept as they came**, since
  later tests may use what they say: look before you commit a recording of
  a real account.

## Mock server

```sh
hermetic mock cassettes/api.json --port 4010
hermetic mock openapi.yaml --port 4010
```

`hermetic mock` answers requests on a local port the way the API would,
for a front end or another service to use when the API doesn't exist yet
or can't be reached:

- **From a cassette**, each request gets the response recorded for it. The
  same request asked again gets the next recorded answer, then the last
  one again (so a GET after a POST can show what the POST made).
- **From an OpenAPI description**, each documented operation answers with
  its example, or a body made from its schema, and the first success
  status it lists. Ask for another documented status with
  `Prefer: code=404`.
- Anything else gets a 404 saying what's missing. Each request is printed
  (`--quiet` to stop it). It listens on 127.0.0.1 unless `--host` says
  otherwise.
