# Hermetic in CI

`hermetic test` exits with 1 when a test fails, so any CI system can run
it. This page covers what helps there: reports, and checking responses
against the API's description.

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

`hermetic docs` takes the same options.

### GitHub Actions

```yaml
- name: API tests
  run: hermetic test api/ --env ci --report report.html --junit junit.xml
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
