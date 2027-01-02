# Hermetic in CI

`hermetic test` exits with 1 when a test fails, so any CI system can run
it. This page covers what helps there: reports, and checking responses
against the API's description (contracts).

## Reports

```sh
hermetic test api/ --env ci --report report.html --junit junit.xml
```

- **`--report FILE`** writes one HTML page: a summary, then every test,
  with failed ones open to show what failed, what scripts printed, and the
  request and response. It has no scripts and loads nothing, so it opens
  anywhere: attach it to the CI run or a pull request. It follows the
  reader's light or dark mode.
- **`--junit FILE`** writes JUnit XML (a test suite per file, a test case
  per test), which GitHub Actions, GitLab, Jenkins, Azure DevOps and
  CircleCI show as test results.

Reports never show secret headers (Authorization, cookies, API keys), and
take those values out wherever else they appear, such as in a response
that echoes the request. JSON fields named like `password`, `token` or
`secret` show as `<redacted>`. Bodies over 20 KB are cut short.

The report ends with a sequence diagram of the run: who was called, in
order, with each status. It is drawn into the page itself. See
[Diagrams of your API](uml.md).

`hermetic docs` and `hermetic uml` take the same options.

## Contracts

```sh
hermetic test api/ --contract openapi.yaml
```

With `--contract`, every response is also checked against the API's
OpenAPI description (3.0 or 3.1: your own, or the one
[`hermetic docs`](api-docs.md) wrote):

- its path and method must be documented (a path with a server prefix,
  like `/api`, is matched after the prefix; `/users/me` before
  `/users/{id}`);
- its status must be one of the operation's responses (`404`, `4XX` or
  `default`);
- its Content-Type must be one the response documents;
- a JSON body must fit the response's schema.

A test whose response breaks the contract fails, saying where:

```text
  ✗ Get user (12 ms)
      contract: body.email: expected string, got null
      contract: body: name is required but missing
```

Values the test saved still reach the tests after it, so one broken field
doesn't skip the rest of the run.

The schema checks cover what API descriptions use: `type` (and 3.0's
`nullable`), `enum`, `const`, `properties`, `required`,
`additionalProperties`, `items`, `allOf`, `anyOf`, `oneOf`, `not`, number
and length limits, `pattern`, `minItems`/`maxItems`, `uniqueItems`, and
`$ref`s within the file. `format` isn't checked (JSON Schema treats it as a
note by default), nor are `$ref`s to other files.

A good loop: `hermetic docs` once, edit the file into the contract you
mean, commit it, and run `hermetic test --contract` in CI so a change to
the API's responses shows up as a failed test.

## In GitHub Actions

```yaml
- name: API tests
  run: hermetic test api/ --env ci --contract openapi.yaml --report report.html --junit junit.xml
- uses: actions/upload-artifact@v4
  if: always()
  with:
    name: api-test-report
    path: report.html
- uses: mikepenz/action-junit-report@v5
  if: always()
  with:
    report_paths: junit.xml
```
