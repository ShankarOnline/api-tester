# Scripts

A request can run JavaScript before it is sent and after its response
arrives: to sign in and keep a token, build a value, check something the
Assert tab can't, or pass a value to the next request. Hermetic runs the
scripts Bruno, Postman and the JetBrains HTTP Client write, as they are.

## Where scripts live

| Format | Before the request | After the response | Tests |
| --- | --- | --- | --- |
| Bruno `.bru` | `script:pre-request { }` | `script:post-response { }` | `tests { }` |
| OpenCollection YAML | `runtime.scripts` `before-request` | `after-response` | `tests` |
| `.http` (JetBrains) | `< {% ... %}` above the request | `> {% ... %}` or `> handler.js` below it | (in the handler) |
| Hermetic `.toml` | `script.pre = """..."""` | `script.post = """..."""` | (in `script.post`) |

A Bruno collection's `collection.bru` and each folder's `folder.bru` can
have scripts too. They run around the request's own, as in Bruno: before
the request the collection's first, then each folder's, then the request's;
after the response the request's first, then the folders', then the
collection's.

In a Hermetic `.toml` file:

```toml
[[test]]
name = "Create user"
method = "POST"
url = "/users"
json = { name = "Ada" }

[test.script]
pre = '''
bru.setVar("stamp", Date.now());
req.setHeader("X-Request-Id", "run-" + bru.getVar("stamp"));
'''
post = '''
test("made a user", () => expect(res.body.id).to.be.a("number"));
bru.setVar("user_id", res.body.id);
'''
```

In the desktop app, the **Script** tab edits the scripts before and after,
and the **Tests** tab a Bruno request's tests. What a script prints with
`console.log` shows under **Checks**, with the values it set.

## What a script can use

One set of objects serves scripts written for any of the three tools.

**Bruno**

- `bru.setVar(name, value)`, `bru.getVar(name)`, `bru.hasVar`,
  `bru.deleteVar`, `bru.setEnvVar` / `bru.getEnvVar`,
  `bru.getProcessEnv(name)` (from the collection's `.env`),
  `bru.getEnvName()`, `bru.interpolate("{{name}}")`,
  `bru.runner.skipRequest()`, `await bru.sleep(ms)`
- `req.getUrl()` / `setUrl`, `getMethod` / `setMethod`, `getHeader` /
  `setHeader` / `deleteHeader` / `getHeaders`, `getBody` / `setBody`
  (objects are sent as JSON)
- `res.status`, `res.body` (parsed if it's JSON), `res.headers`,
  `res.responseTime`, `res.getStatus()`, `res.getHeader(name)`,
  `res.getBody()`, and `res("items[0].id")` to query the body
  ([below](#querying-the-response))
- `test(name, fn)` and `expect(value)`: `to.equal`, `eql`, `a` / `an`,
  `include`, `property`, `lengthOf`, `above` / `below` / `least` / `most`,
  `within`, `match`, `oneOf`, `keys`, `members`, `ok` / `true` / `false` /
  `null` / `undefined` / `exist` / `empty`, and `not` before any of them

### Querying the response

`res(path)` picks values out of a JSON body with Bruno's query:

```js
res("customer.orders.items.amount")   // every amount, as one list
res("..amount")                       // the same: ".." looks at any depth
res("..items[0].amount")              // [n] indexes
res("..items[?].amount", (i) => i.amount > 20)   // [?] filters with a function
res("..items[?]", { id: 2 })                     // or an object to match
res("..amount[?]", (a) => a * 2)                 // a function can map, too
```

A name reaches into every item of a list, nothing found is `undefined`,
and each `[?]` takes the next argument.

**Postman**

- `pm.environment`, `pm.variables`, `pm.globals`, `pm.collectionVariables`:
  `get`, `set`, `has`, `unset`, `replaceIn`
- `pm.test(name, fn)`, `pm.expect(value)`
- `pm.request.url`, `pm.request.headers.get/add/upsert/remove`
- `pm.response.code`, `pm.response.json()`, `pm.response.text()`,
  `pm.response.headers.get(name)`, `pm.response.to.have.status(201)`,
  `pm.response.to.have.header(name)`, `pm.response.to.be.ok`

Insomnia's scripts use the same API as `insomnia.*` (`insomnia.test`,
`insomnia.environment.set`, `insomnia.response.json()`...), and run too.

**JetBrains HTTP Client**

- `client.global.set(name, value)` / `get`, `client.test(name, fn)`,
  `client.assert(condition, message)`, `client.log(...)`
- `request.variables.set/get`, `request.url.getRaw()`,
  `request.headers.findByName(name)`
- `response.status`, `response.body` (parsed if it's JSON),
  `response.headers.valueOf(name)`, `response.contentType.mimeType`

Variables a script sets are used by the rest of the request (a
pre-request script runs before `{{placeholders}}` are filled in) and by the
requests after it, even when one of the request's checks failed.

A `test()` that throws is a failed check, named after the test. An error in
the script itself fails the request, with the script's message.

## Safe Mode and Developer Mode

Scripts run in **Safe Mode** by default. The JavaScript engine (QuickJS,
built into Hermetic) has no way to read files, open network connections or
start programs: a script sees only the request, the response and the
variables, and hands back what it changed. `require`, `fetch` and
`pm.sendRequest` aren't there. A script that runs for more than 5 seconds,
or uses more than 64 MB, is stopped.

**Developer Mode** lets scripts run **external commands**: a script whose
first line is `#!` runs as that program, in any language.

```text
#!python3
import json, sys
data = json.load(sys.stdin)
token = data["response"]["body"]  # the response, as text
print(json.dumps({"vars": {"token": token[:16]}}))
```

The command gets everything a JavaScript script gets, as JSON on stdin
(`phase`, `name`, `request`, `response`, `vars`, `env_name`), and answers
with JSON on stdout:

```json
{ "vars": { "token": "..." }, "tests": [{ "name": "ok", "ok": true }], "logs": [] }
```

Anything it prints on stderr shows as its console output. `#!node`,
`#!bun`, `#!python3`, `#!ruby`, `#!bash`, `#!pwsh` and
`#!/usr/bin/env NAME` all work, if the program is installed.

Turn Developer Mode on with `hermetic test --dev`, or with the **Developer
Mode** switch under a collection in the app (remembered for that collection
on this computer only). A repository can't turn it on for itself, so
opening a collection someone sent you never runs their programs. Use it
only for collections you trust.

## Not yet

- Rhai scripts and no-code steps
- `require()` of npm packages, and `pm.sendRequest` / `bru.sendRequest`
  (both need the network)
- Cookies (`bru.cookies`) and `bru.setNextRequest` (requests run in order)
