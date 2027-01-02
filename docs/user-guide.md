# User guide

This guide is for someone who has never tested an API before. It walks
through the everyday jobs in the Hermetic desktop app, one at a time:
what you are trying to do, where to click, what the screen looks like and
what you should see afterwards. The last section does the same first steps
on the command line.

Every screenshot here is of the real app. The other pages of this
handbook go deeper; each section ends with a link to the page that has
the details.

## What Hermetic does

An **API** is a way for one program to ask another for something over the
network. Your program sends a **request** ("give me the list of teas");
the API sends back a **response** (the list, or an error). Testing an API
means sending requests and checking that the responses are right.

Hermetic does that in two ways: a desktop app with buttons and screens,
and a command called `hermetic` that you type in a terminal. Both use the
same engine, so they behave the same. Your requests are kept as small text
files in a folder on your computer. Nothing is sent to a cloud, and there
is no account.

![The parts of Hermetic: you use the desktop app or the command line; both use one engine, which reads your files and talks to your API](diagrams/overview.svg)

## Words you will meet

| Word | What it means |
| --- | --- |
| **Request** | What you send to an API: a method, a URL, and sometimes headers and a body. |
| **Method** | What you want done: `GET` reads something, `POST` makes something new, `PUT` and `PATCH` change it, `DELETE` removes it. |
| **URL** | The address the request goes to, like `http://127.0.0.1:4010/teas`. |
| **Header** | A named extra line sent with a request or a response, like `content-type: application/json` (what kind of data the body is). |
| **Body** | The data itself. For most APIs it is JSON, a text format that looks like `{ "name": "Assam" }`. |
| **Response** | What the API sends back: a status code, headers and a body. |
| **Status code** | A three-digit number that says how it went. `200` is OK, `201` is "made", `404` is "not found", `500` is "the server broke". Codes from 200 to 299 mean success; 400 to 499 mean the request was wrong; 500 to 599 mean the server failed. |
| **Check** (or **assertion**) | Something you expect of a response, such as "the status is 200" or "the name is Assam". Hermetic compares the response with it and says *passed* or *failed*. |
| **Test** | A request together with its checks. |
| **Test file** | A text file (`.toml`) holding one or more tests, run from top to bottom. |
| **Collection** | A folder of requests, with settings they share. |
| **Variable** | A named value, written `{{name}}` where it is used, so one change updates every request. |
| **Environment** | A named set of variable values, such as `local` and `staging`, so the same requests can run against different servers. |
| **Authentication** (auth) | How a request proves who is asking: a password, a token or a key. |
| **Webhook** | A request that goes the other way: a service calls *your* program when something happens (a payment succeeds, say). |
| **Fixture** | A webhook saved as a file, so it can be sent again whenever you like. |
| **Mock server** | A stand-in that answers like an API, for when the real one does not exist yet or cannot be reached. |

## Before you start: a practice API

To try things safely you need an API to send requests to. This guide uses
a small practice one, the **Tea shop**. It runs on your own computer and
uses no internet. Hermetic's command-line tool can play it for you with
its [mock server](#recordings-offline-runs-and-the-mock-server).

Save this as a file called `tea-shop.yaml`:

```yaml
openapi: 3.0.3
info: { title: Tea shop, version: 1.0.0 }
paths:
  /teas:
    get:
      responses:
        "200":
          description: The teas in the shop.
          content:
            application/json:
              example:
                - { id: 1, name: Assam, kind: black, price: 4.5, in_stock: true }
                - { id: 2, name: Sencha, kind: green, price: 6.0, in_stock: true }
  /teas/{id}:
    get:
      responses:
        "200":
          description: One tea.
          content:
            application/json:
              example: { id: 1, name: Assam, kind: black, price: 4.5, in_stock: true }
  /orders:
    post:
      responses:
        "201":
          description: The order was made.
          content:
            application/json:
              example: { id: 501, tea_id: 1, grams: 100, status: pending }
```

Then, in a terminal, start it and leave it running:

```sh
hermetic mock tea-shop.yaml
```

```
Mock of tea-shop.yaml (3 operations) on http://127.0.0.1:4010 (Ctrl+C stops it)
```

The practice API is now at `http://127.0.0.1:4010`. (`127.0.0.1` means
"this computer"; `4010` is the port, a numbered door on it.)

A fuller copy of the Tea shop, with a ready-made collection of requests,
is in the repository's [`samples/guide`](../samples/guide) folder; the
screenshots in this guide were taken with it. If you have only the
desktop app, or would rather use an API of your own, put its address
wherever this guide says `http://127.0.0.1:4010`.

## The window

Start Hermetic. The first time, it opens on the **Webhooks** screen.

![Hermetic when it first opens: the menu bar, the five screen buttons, and the Webhooks screen with Start catching](images/first-launch.png)

From the top:

- **The menu bar**: *File*, *Edit*, *View* and *Help*.
- **The screen buttons**: *Webhooks*, *Tests*, *Collections*, *Editor* and
  *Help*. Click one to change screen, or press Ctrl+1 to Ctrl+5. Hermetic
  remembers which screen you were on.
- **The screen itself**, below. Most screens have a list on the left and
  the thing you picked on the right.

| Screen | What you do there |
| --- | --- |
| **Webhooks** | Catch the webhooks your app is sent, look at them, save them and send them again. |
| **Tests** | Make test files, build the requests in them, send them, and run them all. |
| **Collections** | Open a whole folder of requests as a tree, edit them and run a folder at a time. |
| **Editor** | A plain text editor, for a quick edit of any file. |
| **Help** | This handbook. |

## Send your first request

**What you are doing:** asking the practice API for its list of teas, and
looking at what comes back.

![Sending one request: you press Send, Hermetic fills in the variables and sends the request, the API answers, Hermetic runs the checks and shows you the result](diagrams/send-request.svg)

1. Click **Tests** at the top.
2. Click **New file…**. A file window opens: choose a folder, name the
   file `first.toml` and save. (Requests live in files, so Hermetic asks
   for the file first.)

The request editor opens, with one request, *health check*, already in the
file to start you off.

![A new test file in the request editor: the list of requests on the left, the method, URL and Send button, the request's tabs, and the empty response pane](images/request-editor-new.png)

The parts of the editor:

- **Requests** (left): the requests in this file. **+** adds one.
- **The request's name** (top), then the **method** (`GET`), the **URL**
  and the **Send** button.
- **Params, Body, Headers, Checks, Save**: tabs for the rest of the
  request.
- **Response, Headers, Sent, Checks** (right): what came back.

3. Click the name *health check* and type `List teas` in its place.
4. Click in the URL box, clear it and type
   `http://127.0.0.1:4010/teas`.
5. Leave the method as `GET`, and click **Send** (or press Ctrl+Enter).

![The response to the first request: 200 OK, the time and size, and the list of teas as coloured JSON](images/first-request.png)

**What you should see:** on the right, **200 OK** in green, how long it
took (`3 ms`) and how big the body is (`317 B`), and under them the body:
the list of teas. A tick appears beside the request on the left.

Reading the response:

- **Response** shows the body. For JSON, the *Filter* box above it shows
  just a part: try `$[*].name`.
- **Headers** lists the response's headers.
- **Sent** shows exactly what Hermetic sent, which is the first place to
  look when an API says the request was wrong.
- **Checks** says which checks passed. The next section is about those.

If you see a red message instead of a response, nothing answered at that
address: check that the practice API is still running in its terminal,
and the port number in the URL.

### A request with a body

A `POST` request usually carries a body: the data for the thing being
made. Pick `POST` as the method, open the **Body** tab, choose **JSON**
and type the data.

![A POST request with a JSON body on the Body tab, and the response 201 Created with the new order](images/curl-added.png)

The status here is **201 Created**: the API made an order and sent it
back, with the `id` it was given.

## Checks: say what a good response is

**What you are doing:** telling Hermetic what to expect, so it can say
*passed* or *failed* for you, now and every time the request runs again.

1. On the request's **Checks** tab, **Status** already says `200`.
2. Under **JSON values**, type `/0/name` in the *JSON Pointer* box and
   `"Assam"` (with the quotes) in *Expected*. A JSON Pointer is the path
   to one value in the body: `/0/name` is "the first item's name".
3. Click **Send**, then the **Checks** tab on the right.

![The Checks tab with a status check and a JSON value check, and the response's Checks tab saying all checks passed](images/checks.png)

**What you should see:** *✓ All checks passed.* When a check does not
hold, the request gets a red ✗ and the Checks tab says what was expected
and what came back:

![A failed check: the response's Checks tab says json /0/name: expected "Darjeeling", got "Assam"](images/check-failed.png)

A failed check does not always mean the API is wrong. Sometimes the check
is. Read both values, then decide which to fix.

The other boxes: **Body contains** looks for a piece of text anywhere in
the body, and **Headers** checks a response header's exact value.

More: [`[test.expect]`](test-files.md#testexpect) lists every kind of
check.

## Variables and environments

**What you are doing:** writing the API's address once, so that moving
from your own machine to a test server is one choice, not an edit to
every request.

A **variable** is a named value. Write `{{name}}` in a URL, header or body
and Hermetic puts the value there as it sends. One variable is special:
a URL that starts with `/` is added to `base_url`.

1. Click **Variables & environments** at the top of the request list.
2. Under **Variables**, set `base_url` to `http://127.0.0.1:4010`.
3. Under **Environments**, each card is one environment. Name one
   `staging` and give it its own `base_url`. **+ Environment** adds
   another.

![The Variables and environments page: base_url under Variables, and an environment called staging with its own base_url](images/variables.png)

4. Go back to *List teas* and change its URL to just `/teas`.

![The request with the URL /teas: the line under it shows the whole address, http://127.0.0.1:4010/teas](images/base-url.png)

**What you should see:** under the URL, the whole address that will be
used. Pick an environment from the box at the top right (it says *No
environment*) and that line changes to the environment's address.

When the same name is set in more than one place, this is the order:

![Which value a variable gets: the command line's --var first, then a data file's row, then the environment, then the file's or collection's variables](diagrams/variables.svg)

More: [Variables](test-files.md#variables) and
[Environments and `base_url`](test-files.md#environments-and-base_url).

## Save your work and run it as a test

**What you are doing:** keeping the requests in their file, then running
the whole file in one go.

1. Click **+** above the request list to add a second request. Name it
   `Get one tea` and give it the URL `/teas/1`.
2. Click **Save** at the top right, or press Ctrl+S. The dot beside the
   file's name (it means unsaved changes) goes away.
3. Click **← Files** to go back to the list of test files.
4. Click **Run**.

![The Tests screen after a run: All passed, 2 passed, 0 failed, 0 skipped, with a tick and a time beside each test](images/tests-run.png)

**What you should see:** each test gets a ✓ as it finishes, and a line of
totals. A test that fails gets a ✗ with the reason under it.

![Running a file of tests: each test in turn is filled in, sent and checked; values it saves go to the tests after it](diagrams/run-tests.svg)

On this screen: **Add files…** puts test files you already have on the
list, **Edit** opens the selected file in the request editor, **Run all**
runs every file on the list, and **Environment** picks the environment
they run in. **Remove** takes a file off the list; the file itself stays.

The file you saved is plain text, and short enough to read:

```toml
[vars]
base_url = "http://127.0.0.1:4010"

[env.staging]
base_url = "https://staging.example.com"

[[test]]
name = "List teas"
url = "/teas"

[test.expect]
status = 200
json = { "/0/name" = "Assam" }
```

Keep such files in git beside your code, so the tests change with it.

One test can hand a value to the next. On a request's **Save** tab, give a
variable name and the JSON Pointer of a value in the response (`order_id`
and `/id`); later requests use it as `{{order_id}}`.

More: [Writing tests](test-files.md) has the whole file format.

## Collections: a folder of requests

**What you are doing:** opening a whole folder of requests as a tree, so
that a real API with many requests stays in order.

A **collection** is a folder. Hermetic opens three kinds: its own (a
folder with a `hermetic.toml` file in it), a Bruno collection, and a
folder of `.http` files. The requests stay in their files; Hermetic edits
them where they are.

1. Click **Collections** at the top.

![The Collections screen before a collection is open, with Open collection and Import Postman or OpenAPI](images/collections-empty.png)

2. Click **Open collection…** (or *File → Open collection…*, Ctrl+Shift+O)
   and choose the folder. To follow along, use the `tea-shop` folder in
   [`samples/guide`](../samples/guide).
3. Click a request in the tree on the left to open it.

![An open collection: the tree of folders and requests on the left, one request open with its Assert tab, and its response](images/collection.png)

On the left: the collection's name, **Import…** and **Open…**, a box to
filter the requests, the environment, and the tree. Each folder's row has
small buttons: **⚙** opens its settings, **+** adds a request, and **▶**
runs every request in it.

A request here has more tabs than on the Tests screen: *Params, Body,
Headers, Auth, Vars, Assert* and *Script*. **Assert** is where the checks
go on this screen: an expression, then an operator and a value, such as
`res.status` and `eq 200`. **Vars** is where values are saved for later
requests.

4. Click **▶** beside *All requests* to run the whole collection.

![A run of the whole collection: 4 passed, with a tick beside each request](images/collection-run.png)

**What you should see:** the results, one line for each request. *Run
again* repeats the run, and *Back to the request* closes the results.

The **⚙** button on *All requests* opens the collection's settings:
headers, variables and auth that every request below shares.

![Collection settings, on the Vars tab: the variables baseUrl and token, shared by every request](images/collection-settings.png)

More: [Collections](test-files.md#collections-a-folder-of-test-files),
[Bruno collections](bruno.md) and [`.http` files](http.md). The branch
button that appears when the folder is in git is explained in
[Git in the app](git.md).

## Authentication: requests that need a key

**What you are doing:** sending a request to an API that only answers
callers it knows.

Most APIs want proof of who is asking, sent with each request. The common
kinds are a **token** (a long secret string, sent in an `Authorization`
header as `Bearer …`), a **username and password** (Basic), and an **API
key** (a secret in a header or in the URL).

1. On the **Collections** screen, open a request and click its **Auth**
   tab.
2. Choose the kind from the **Auth** list: *Bearer token*, *Basic*, *API
   key*, *Digest*, *OAuth 2* or *AWS Signature v4*. *Inherit from folder*
   uses whatever the folder or the collection has set.
3. Fill in the boxes. Write a variable such as `{{token}}` there, not the
   secret itself, and set the variable in the collection's settings or an
   environment.
4. Click **Send**, then **Sent** on the right.

![The Auth tab set to Bearer token with the value {{token}}, and the Sent tab showing the authorization header that went with the request](images/auth.png)

**What you should see:** under **Sent**, the `authorization` header that
went with the request, with the variable's value in place.

A real token is a secret. Do not save one in a file that goes into git:
see [Keeping secrets out of git](secrets.md) for where it goes instead.
The practice token in the picture is not a secret.

To set auth once for many requests, use the **⚙** settings of a folder or
of the collection, on its *Auth* tab.

### Signing in with OAuth 2

Some APIs do not hand out a fixed token. You sign in on a web page, and
the API gives Hermetic a token that lasts a while. That is OAuth 2.
Choose *OAuth 2* on the Auth tab and the grant *Authorization code (sign
in in the browser)*; the first time a request needs the token, this
happens:

![OAuth 2 sign-in: Hermetic opens your browser at the sign-in server, you sign in, the browser comes back with a code, and Hermetic trades the code for a token that it sends with the request](diagrams/oauth2.svg)

After that the token is reused until it runs out, so you sign in once.
The token is kept in your cache folder, never in the collection.

More: [Auth](auth.md), and
[Signing in in the browser](auth.md#signing-in-in-the-browser).

## Webhooks: catch one, keep it, send it again

**What you are doing:** seeing exactly what a service sends your program,
and sending the same thing to your own code as often as you need.

A **webhook** is a request that comes *to* you. A payment service, for
one, calls an address of yours when a payment succeeds. To test the code
that receives it (your **handler**), you need a real one to look at and a
way to send it again. Hermetic's **catcher** is a small server on your
machine that accepts any request and shows it to you.

![Catching a webhook and replaying it: the catcher receives the webhook and shows it; you save it as a fixture; replay sends the same webhook to your handler](diagrams/webhook.svg)

### Catch

1. Click **Webhooks** at the top.
2. Leave **Host** `127.0.0.1` and **Port** `7878` as they are, and click
   **Start catching**.

![The Webhooks screen while catching: the address http://127.0.0.1:7878 with a green dot, and a curl command to try](images/webhooks-waiting.png)

**What you should see:** a green dot and the catcher's address. Clicking
the address copies it.

3. Point the service (or your own app) at that address. To try it with
   nothing else, paste the `curl` command the screen shows into a
   terminal, or use Hermetic's own command:

```sh
hermetic send -X POST http://127.0.0.1:7878/hooks/payments \
  -H 'content-type: application/json' \
  -d '{"type":"payment.succeeded","data":{"id":"pay_123","amount":2500}}'
```

![A caught webhook: the list on the left, and on the right its method and path, the Replay box, its headers and its body](images/webhook-caught.png)

**What you should see:** each webhook appears in the **Caught** list the
moment it arrives. Click one to see where it came from, its headers and
its body. **Clear** empties the list; **Stop** stops the catcher.

### Keep

4. Click **Save as fixture…** and choose a folder. The webhook is written
   there as a small file, exactly as it arrived.
5. To look at saved fixtures later, click **Open…** above the list and
   choose the folder. It appears as a second tab beside *Caught*.

![A folder of fixtures open on the Webhooks screen: the fixtures tab beside Caught, and one saved webhook](images/fixtures.png)

### Send it again

6. In the **Replay** box, type the address of your handler, such as
   `http://localhost:3000/webhooks`, and click **Send**.

![After a replay: 200 OK, the time and the size of the handler's answer, under the Replay box](images/webhook-replay.png)

**What you should see:** your handler's answer: its status, the time and
the size. *Response headers and body* opens the rest.

Services sign their webhooks so that a handler can tell a real one from a
fake. If your handler checks signatures, choose *Re-sign: Stripe*,
*GitHub* or *Shopify* in place of *As recorded* and type your test
signing secret. The secret stays in the window's memory and is never
saved.

More: [Webhooks in a test](test-files.md#webhooks-in-a-test),
[Signatures](test-files.md#signatures) and
[Recording and replaying webhooks](test-files.md#recording-and-replaying-webhooks).

## Import from Postman, OpenAPI or curl

**What you are doing:** bringing in requests you already have, so you do
not type them again.

![Importing: you pick the file and a place; Hermetic reads it, writes a new collection folder and opens it](diagrams/import.svg)

### A collection or an API description

Hermetic reads a Postman, Insomnia or Hoppscotch collection, a HAR file
saved from a browser, or an OpenAPI description (a file that lists an
API's requests), and makes a collection from it.

1. Click **Collections**, then **Import Postman or OpenAPI…** (with a
   collection open it is the **Import…** button; *File → Import Postman
   or OpenAPI…* does the same).
2. Choose the file to import.
3. Choose where the new collection goes. It gets a folder of its own
   there.

![After an import: the new collection's tree, and the message Imported 4 requests](images/import-done.png)

**What you should see:** the new collection opens, and a message says how
many requests came over. Anything that could not be brought over is
listed in that message. The file you imported is not changed.

### One request from a curl command

API documentation and browser developer tools often give a request as a
`curl` command. On the **Tests** screen, open a file with **Edit**, click
**curl** above the request list, paste the command and click **Add
request**.

![The curl box in the request editor, with a pasted curl command and the Add request button](images/curl-paste.png)

**What you should see:** a new request with the command's method, URL,
headers and body filled in. The other way round, the **</>** button
beside *Send* copies a request as a curl command.

More: [Importing from other tools](import.md) and
[curl](test-files.md#curl).

## Recordings, offline runs and the mock server

These two are done on the command line. They let tests run with no API
to call at all.

### Record once, run offline

A **cassette** is a file of recorded responses. The first run calls the
API and records; every run after plays the recording back and calls
nothing, so the tests work offline and give the same answers each time.

```sh
hermetic test tea-shop --cassette teas.json
```

```
Recording responses into teas.json
```

Run the same command again and it says *Playing responses from
teas.json*.

![A cassette: the first run calls the API and records each response; later runs look each request up in the file and the API is not called](diagrams/cassette.svg)

Add `--record` to record again when the API has changed.

### A stand-in API

`hermetic mock` answers requests on a local port the way an API would,
from a cassette or from an OpenAPI description. The practice API in this
guide is one.

```sh
hermetic mock tea-shop.yaml --port 4010
```

![The mock server: it reads a cassette or an OpenAPI file, then answers each request with the recorded response or the documented example, or 404 if nothing matches](diagrams/mock.svg)

More: [Recorded responses](suites.md#recorded-responses-cassettes) and
[Mock server](suites.md#mock-server).

## Help and the handbook

The whole handbook, this guide included, is inside the program. It needs
no internet, and it is always the one for the version you are running.

- Press **F1**, or click **Help** at the top (Ctrl+5).
- The **Help** menu opens a page directly.
- Type in **Search the handbook** to find a word on any page; click a
  result to go there.
- **← Back** returns to the page you came from. **Read online ↗** opens
  the newest version of the page in your browser, if you want it.
- **Save as HTML…** writes the whole handbook as one file, pictures
  included, to keep, send or print to PDF.

![The Help screen showing this guide: the search box and the list of pages on the left, the page on the right](images/help.png)

![The Help menu, with a line for each page of the handbook](images/menu-help.png)

*Help → About Hermetic* shows the version, and *Report a problem…* opens
the project's issue page.

## The same steps on the command line

Everything above can be done by typing, which is how tests run in
scripts and on build servers. Open a terminal.

**Send one request** and print the response:

```sh
hermetic send http://127.0.0.1:4010/teas/1
```

```
HTTP/1.1 200 OK
content-type: application/json
content-length: 87

{
  "id": 1,
  "name": "Assam",
  "kind": "black",
  "price": 4.5,
  "in_stock": true
}
```

The first line is the status, then the headers, a blank line and the
body. Other methods, headers and a body:

```sh
hermetic send -X POST http://127.0.0.1:4010/orders \
  -H 'content-type: application/json' -d '{"tea_id": 1, "grams": 100}'
hermetic send http://127.0.0.1:4010/teas --filter '$[*].name'   # part of the JSON
```

**Run a test file**, the one made in the app earlier:

```sh
hermetic test first.toml
```

```
first.toml
  ✓ List teas (2 ms)
  ✓ Get one tea (1 ms)

2 tests: 2 passed, 0 failed, 0 skipped
```

A failed check is printed under its test, and the command ends with exit
code 1, which is how a script or a build server knows something failed:

```
  ✗ List teas (2 ms)
      json /0/name: expected "Darjeeling", got "Assam"
```

**Pick an environment, or set a variable:**

```sh
hermetic test first.toml --env staging
hermetic test first.toml --var base_url=http://127.0.0.1:4010
```

**Run a collection** (a folder), or one folder inside it:

```sh
hermetic test tea-shop
hermetic test tea-shop/orders
```

**Catch webhooks** and save each one as a fixture, then **send them
again**:

```sh
hermetic catch --port 7878 --record fixtures/
hermetic replay fixtures/*.toml --to http://localhost:3000/webhooks
```

**Import** a collection, and **read this handbook**:

```sh
hermetic import tea-shop.yaml --to imported/
hermetic manual                      # the list of pages
hermetic manual user-guide           # print this guide
hermetic manual --out handbook.html  # every page as one file, pictures included
```

`hermetic --help` lists the commands, and `hermetic test --help` (or any
other command) lists its options.

## Where to go next

- [Writing tests](test-files.md): the whole test-file format.
- [Auth](auth.md) and [Keeping secrets out of git](secrets.md).
- [Scripts](scripts.md): a little code before a request or after a
  response, when a check needs more than a value.
- [Suites, recordings and mocks](suites.md): run folders in order, with
  data files.
- [Reports, contracts and CI](ci.md): run the tests on every change.
- [API docs from your tests](api-docs.md) and
  [Diagrams of your API](uml.md): let the tests describe and draw the API.
- [Importing from other tools](import.md).
- [Getting started](../README.md): downloads, and everything Hermetic
  does on one page.
