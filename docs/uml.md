# Diagrams of your API

Your tests already know how your API works: which requests are sent, in
what order, what comes back, and which webhooks follow. `hermetic uml`
runs the tests and draws that as three diagrams:

```sh
hermetic uml collection/ --env local
hermetic uml tests/*.toml fixtures/ --out docs/diagrams --format mermaid,svg
```

It takes the same files and options as `hermetic test` (`--env`, `--var`,
`--cassette`, `--timeout`, `--dev`...), prints the results the same way,
then writes the diagrams into a folder: `uml`, or the one `--out` names.

## A small example

The Tea shop from the [User guide](user-guide.md) has four requests: two
about teas, then an order is placed and fetched. With its practice API
running on this computer:

```sh
hermetic mock samples/guide/tea-shop.yaml        # in one terminal
hermetic uml samples/guide/tea-shop              # in another
```

```
4 tests: 4 passed, 0 failed, 0 skipped

Wrote 10 diagrams of Tea shop:
  uml/sequence.mmd
  uml/classes.mmd
  ...
```

The three pictures below are the SVG files it wrote, as they are.

### The sequence diagram

Who calls whom, in order: you start the run, Hermetic sends each request,
the API answers.

![Sequence diagram of the Tea shop: you run the collection; in the teas folder Hermetic sends GET /teas and GET /teas/{tea_id} to 127.0.0.1:4010 and gets 200 OK; in the orders folder it sends POST /orders with Bearer auth, gets 201 Created and saves order_id, then uses order_id in GET /orders/{order_id}; at the end, 4 passed](diagrams/uml-sequence.svg)

- Each **folder** (or file) of tests has a frame of its own.
- A request is its **method and path**, with the way it signed in after
  it: `POST /orders (Bearer)`. The answer is the **status**.
- A part of the path that changes is named, not written out:
  `/orders/501` is `/orders/{order_id}`, as in [`hermetic docs`](api-docs.md).
- A yellow note shows a value **saved** from a response, and where a later
  request **uses** it.
- A **webhook** the test waited for is an arrow from the API back to the
  *Webhook catcher*.
- With **OAuth 2**, the token request is drawn once, before the first
  request that needs the token.

The same diagram as Mermaid text (`uml/sequence.mmd`):

```
sequenceDiagram
    actor p0 as You
    participant p1 as Hermetic
    participant p2 as 127.0.0.1:4010
    p0->>p1: run Tea shop
    rect rgb(241, 245, 249)
    Note over p1,p2: teas
    p1->>p2: GET /teas
    p2-->>p1: 200 OK
    p1->>p2: GET /teas/{tea_id}
    p2-->>p1: 200 OK
    end
    ...
```

### The data model

A class for each kind of JSON object the tests sent or got back, with its
fields and their types.

![Class diagram of the Tea shop: Tea, a response, with id, name, kind, price and in_stock; OrderRequest, a request, with grams and tea_id; Order, a response, with id, tea_id, grams and status](diagrams/uml-classes.svg)

- The types are worked out the way `hermetic docs` does it, from every
  body seen: `integer`, `number`, `string`, `boolean`, and `date`,
  `date-time`, `uuid`, `uri` or `email` for strings that are always one.
- `note?: string` has a `?` because some objects didn't have the field.
  `string | null` was sometimes null. `Item[]` is a list.
- An object inside another is a class of its own, with an arrow from the
  one that holds it.
- A class is named after the last word of the path: the answer of
  `GET /orders/{order_id}` is `Order`, the body sent to `POST /orders` is
  `OrderRequest`, an error's body is `Error`, a webhook to
  `/hooks/payments` is `PaymentWebhook`. The same run always gives the
  same names.
- The word above the name says where it was seen: *request*, *response*,
  *error* or *webhook*.

### The overview

The services the tests called, their endpoints in groups, and which ones
need auth.

![Overview of the Tea shop: Hermetic calls 127.0.0.1:4010, which has a teas group with GET /teas and GET /teas/{tea_id}, and an orders group with POST /orders and GET /orders/{order_id}, both with Bearer auth](diagrams/uml-components.svg)

A service is a host. The groups are the folders of your tests (or the
first word of the path). A service that sends webhooks has a dashed arrow
back to the *Webhook catcher*.

## The files

| File | What it is |
| --- | --- |
| `sequence.mmd`, `classes.mmd`, `components.mmd` | [Mermaid](https://mermaid.js.org) text. GitHub and GitLab draw it inside a Markdown file, in a code block marked `mermaid`. |
| `sequence.puml`, `classes.puml`, `components.puml` | [PlantUML](https://plantuml.com) text. |
| `sequence.svg`, `classes.svg`, `components.svg` | Pictures, drawn by Hermetic itself. They open in any browser and need nothing else. |
| `api.drawio` | One file with a page for each diagram, to open and edit in draw.io (diagrams.net). Move things, add your own notes, export it from there. |

`--format` picks the kinds: `--format mermaid,svg`. Left out, all four
are written. A diagram with nothing in it has no file: an API that sends
no JSON has no class diagram.

All of them are made from the same facts, so they always agree. The
`.drawio` file is plain text (XML), not compressed, and uses only the
plain boxes and lines every copy of the editor has. Hermetic does not
include draw.io and does not need it: you only need it if you want to
edit that file.

## Without the API: cassettes

With `--cassette` the answers come from a recording, so the diagrams can
be drawn offline, and in CI:

```sh
hermetic uml collection/ --cassette cassettes/shop.json
```

See [Recorded responses](suites.md#recorded-responses-cassettes).

## Recorded webhooks

Webhooks saved by `hermetic catch --record` are drawn too. Give the
fixture files, or their folder, along with the tests or on their own:

```sh
hermetic uml collection/ fixtures/
hermetic uml fixtures/
```

Each one is an arrow from its sender (named by its `User-Agent` header)
to the *Webhook catcher*, its body is a class, and the sender is in the
overview.

## With the API docs, and in the report

- `hermetic docs collection/ --uml docs/uml` writes `openapi.yaml` and
  the diagrams from one run. See [API docs from your tests](api-docs.md).
- The HTML report (`hermetic test --report report.html`) ends with the
  sequence diagram of the run. See [Reports](ci.md).

## In the desktop app

- On the **Collections** screen, click **Diagrams…** above the list of
  requests.
- On the **Tests** screen, pick a file and click **API diagrams**.

Hermetic runs the requests and shows the three diagrams, one on each tab.
*Show as Mermaid text* shows the text instead of the picture, and *Copy
as Mermaid* puts it on the clipboard. **Save files…** asks for a folder
and writes every file listed above into it. *Run again* sends the
requests again.

## Secrets

A diagram is made to be shared, so nothing secret goes into one:

- A diagram shows **names, not values**: methods, paths, status codes,
  the names of fields and their types, the names of variables. Not a
  header's value, not a body, not what a variable holds.
- Auth is shown by its kind only: `(Bearer)`, `(Basic)`, `(API key)`,
  `(OAuth 2)`. The token fetched with OAuth 2 is shown as `••••`.
- The query of a URL is left out, and so are a user name and password
  written into one.
- Every token, password, API key and cookie the run sent or received is
  looked for in each label and replaced with `••••`, in case one was
  also written into a path or a name.
- A part of a path that looks like a key (long, with letters and digits
  mixed) is shown as `••••`: `/bot••••/getMe`.

Look over the files before you commit them all the same, as you would
code.

## The same every time

The same requests and answers give the same files, byte for byte: no
dates, no timings, everything in the order the tests ran. So the diagrams
can live in git beside the collection, and a change to the API shows up
as a diff. With a cassette they are the same on every machine.

Two things change them from one place to the next: the **host** (another
`--env` is another host) and, with a live API, whatever the API answers.

## What it leaves out

- It draws what the tests saw. An endpoint no test calls is not there.
- A test that got no answer at all (the API was not running), or was
  skipped, is not drawn.
- A long run is cut: the sequence diagram draws the first 40 requests and
  says how many more there were. The same request several times in a row
  is drawn once, with `(×3)` after it, and so is a run repeated with
  `--iterations` or a data file. The overview always has every endpoint.
- gRPC calls are in the sequence diagram and the overview. Their
  messages are not in the class diagram: the `.proto` file describes
  those.
- The pictures are laid out simply, and the width of text is estimated,
  since Hermetic does not know your fonts. For a picture to polish, open
  `api.drawio` and move things.
