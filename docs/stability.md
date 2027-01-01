# What stays the same

From version 1.0, the files you write for Hermetic and the commands you
run keep working. This page says exactly what that covers, and how
Hermetic changes without breaking it.

## The promise

**A file that works with Hermetic 1.0 works with every 1.x version, and
means the same thing.** So does a command line.

That covers:

| What | Where it's described |
| --- | --- |
| Test files (`.toml`): every key, and what it does | [test-files.md](test-files.md) |
| Collections of test files: `hermetic.toml`, `folder.toml` | [test-files.md](test-files.md#collections-a-folder-of-test-files) |
| Suite files (`.suite.toml`) and data files (CSV, JSON) | [suites.md](suites.md) |
| Webhook fixtures (the files `catch --record` writes) | [test-files.md](test-files.md#recording-and-replaying-webhooks) |
| Cassettes (recorded responses) | [suites.md](suites.md#recorded-responses-cassettes) |
| The `hermetic` commands, their options, and exit codes: 0 when everything passed, 1 when a test failed or something was wrong | `hermetic help` |
| JUnit reports (`--junit`) | [ci.md](ci.md) |
| What scripts can use: `bru`, `req`, `res`, `test`, `expect`, `pm`, `client` | [scripts.md](scripts.md) |
| `{{variables}}`, `{{process.env.NAME}}`, `{{keychain.NAME}}` | [test-files.md](test-files.md#variables), [secrets.md](secrets.md) |

It is checked, not just written down: copies of each format as it was in
1.0 are kept in [`tests/compat/`](../tests/compat), and every build loads
them and checks what they send. A change that would break your files
fails our tests first.

## How Hermetic changes

- **New things are added; old things stay.** A 1.x version may add a key,
  an option or a command. It doesn't remove one, rename one, or change
  what one does.
- **Defaults don't change.** A test with no `method` is a GET in 1.0 and
  in 1.9.
- **A fix is not a break.** If Hermetic did something the docs say it
  shouldn't, it gets fixed, and the release notes say so.
- **Removing something takes a major version.** Before 2.0 removes
  anything, a 1.x version warns when it is used, for at least six months,
  and says what to write instead.

## Older versions and newer files

A file that uses a key from a newer version doesn't work with an older
Hermetic: it stops with "unknown field", not with a wrong result. To make
that clearer for the people who share your files, say which version the
file needs, on its first line:

```toml
hermetic = "1.2"
```

A Hermetic older than that then says *this file needs Hermetic 1.2 or
later*, and everyone else isn't bothered. Cassettes carry their own format
number for the same reason.

## Other tools' formats

Hermetic runs Bruno collections (`.bru` and OpenCollection YAML) and
`.http` files as they are. Those formats belong to their projects:
Hermetic follows them, and keeps reading the files it reads today. What a
particular version runs from each is listed in [bruno.md](bruno.md) and
[http.md](http.md).

## What isn't covered

These can change in any version, because nothing you write depends on
them:

- how the desktop app looks and where things are in it;
- the words of messages, and the layout of what `hermetic test` prints
  (for a program to read, use `--junit`);
- the look of the HTML report and of the generated API docs page;
- the Rust code inside: `hermetic` is a program, not a library to build
  on, and its crate isn't published for that.

## If we get it wrong

If a 1.x version breaks a file that worked with an earlier one, that is a
bug. [Open an issue](https://github.com/ShankarOnline/hermetic/issues)
with the file: it gets fixed, and the file joins the tests.
