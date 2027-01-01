# gRPC

gRPC is a way for programs to call each other's functions over the
network. A server offers **services**, each with **methods**; a call
sends a **message** and gets one back. What the messages look like is
written in a `.proto` file.

Hermetic calls a method, and checks the answer like any response. You
write the message as JSON, and read the answer as JSON.

## A test

```toml
[[test]]
name = "say hello"
url = "grpc://localhost:50051"
grpc = "helloworld.Greeter/SayHello"     # service/method
proto = "protos/helloworld.proto"        # where the messages are described
headers = { authorization = "Bearer {{token}}" }
json = { name = "Ada" }                  # the message
expect.json = { "/message" = "Hello Ada" }
save = { greeting = "/message" }
```

| Key | What it does |
| --- | --- |
| `url` | The server: `grpc://host:port`, or `grpcs://` for a server that uses TLS. `host:port` alone means `grpc://`. |
| `grpc` | The method to call: the service's full name (with its package), a `/`, and the method. This key is what makes the test a gRPC test. |
| `proto` | The service's `.proto` file, from the test file's folder. Leave it out to [ask the server](#with-no-proto-file). |
| `headers` | The call's metadata (gRPC's name for headers). |
| `json` | The message, as a table. Leave it out to send an empty message. `body` works too, with the message as JSON text. |
| `send` | For a method that takes a stream: the list of messages. Use it instead of `json`. |
| `receive` | Stop after this many answers from a method that sends a stream. Left out, Hermetic waits for the server to finish. |
| `wait_ms` | How long the call may take: 30000 (30 seconds) if left out. |

Auth, variables, `expect`, `save`, scripts and the rest work as in any
test: see [test-files.md](test-files.md).

A file with a gRPC test needs Hermetic 1.1: say so on its first line with
`hermetic = "1.1"`, and an older Hermetic tells its user to update.

## The message, as JSON

Fields are written as they are named in the `.proto` file (`user_id`), or
in camelCase (`userId`). This is protobuf's standard JSON form, so:

- An enum value is its name: `"status": "ACTIVE"`.
- A 64-bit number is text: `"total": "9007199254740993"`.
- `bytes` are base64 text.
- A timestamp is text like `"2027-01-02T10:00:00Z"`, and a duration like
  `"1.5s"`.

A field the message doesn't have, or a value of the wrong kind, stops the
test before anything is sent, and says which field.

## What comes back

| Part | What it is |
| --- | --- |
| Status | 200. gRPC's own result is in the `grpc-status` header. |
| Headers | The response's headers and trailers together. `grpc-status` is `0` when the call worked; `grpc-message` says why it didn't. |
| Body | The answer as JSON. A JSON **list** of the answers when the method sends a stream, so `/0/message` is in the first. `null` when the call failed. |

In the answer, field names are in camelCase (`seenToken`), and every
field is there, even one that is `0`, `""` or `false`.

**A call that ends with a status other than OK fails the test**, and the
result says which: `NOT_FOUND (5): no such user`. To test that a call is
refused, check the `grpc-status` header yourself, and then its value is
what counts:

```toml
[[test]]
name = "an unknown user is not found"
url = "grpc://localhost:50051"
grpc = "users.Users/Get"
json = { id = "nobody" }
expect.headers = { grpc-status = "5" }
```

The numbers are gRPC's: 0 OK, 3 INVALID_ARGUMENT, 5 NOT_FOUND,
7 PERMISSION_DENIED, 13 INTERNAL, 14 UNAVAILABLE, 16 UNAUTHENTICATED, and
[the rest](https://grpc.io/docs/guides/status-codes/).

## Streams

A method can take one message or a stream of them, and answer with one
or a stream. Hermetic reads which from the `.proto` file.

```toml
[[test]]
name = "the server sends three"
url = "grpc://localhost:50051"
grpc = "helloworld.Greeter/LotsOfReplies"
json = { name = "Ada", times = 3 }
expect.json = { "/0/message" = "Hello Ada", "/2/count" = 3 }

[[test]]
name = "the client sends two"
url = "grpc://localhost:50051"
grpc = "helloworld.Greeter/LotsOfGreetings"
send = [{ name = "Ada" }, { name = "Grace" }]
expect.json = { "/message" = "Hello Ada and Grace" }
```

A stream that never ends needs `receive`: the call is stopped after that
many answers.

Hermetic sends all of its messages, then reads the answers. So a method
that streams both ways works when the server doesn't wait for an answer
to be read before it takes the next message. A conversation, where each
message depends on the last answer, can't be written yet.

## With no .proto file

Leave `proto` out and Hermetic asks the server what the service looks
like. This is called **server reflection**, and many servers have it
switched on outside production. Nothing else changes.

If the server doesn't have it, the test says so: name the `.proto` file
instead.

A `.proto` file's `import` lines are looked for in the folder of the
`.proto` file, then the test file's folder, then the collection's (the
folder with `hermetic.toml`). An import written from a folder in
between, like `import "shop/types/money.proto"` in a file under
`protos/shop/orders/`, is found too. The common Google files
(`google/protobuf/timestamp.proto` and the like) are built in.

## In Bruno collections

Bruno's gRPC requests run as they are, in `.bru` files and OpenCollection
YAML:

```bru
meta {
  name: say hello
  type: grpc
  seq: 1
}

grpc {
  url: {{host}}
  method: /helloworld.Greeter/SayHello
  body: grpc
  auth: inherit
  methodType: unary
  protoPath: protos/helloworld.proto
}

metadata {
  x-request-id: 42
}

body:grpc {
  name: message 1
  content: '''
    {
      "name": "Ada"
    }
  '''
}

assert {
  res.body.message: eq Hello Ada
}
```

- `protoPath` is from the collection's folder. With none, the server is
  asked.
- Imports are looked for in the collection's folder, and in the folders
  `bruno.json` lists under `protobuf`, `importPaths`.
- Each `body:grpc` block is one message.
- `receive: 2` in the `grpc` block stops after two answers. This key is
  Hermetic's own: Bruno ignores it, and leaves it out if it saves the
  file. `timeout` in the `settings` block (milliseconds) is how long the
  call may take.
- Assertions, `tests` and post-response scripts see the answer as
  `res.body`, and `res.headers` has `grpc-status`.
- Bruno's own gRPC scripts (`script:grpc:before-call-start` and the
  like) are not run; Hermetic says so when it loads the request.

In the app, a gRPC request opens with its URL, auth, checks and scripts
to edit. Its method, `.proto` file, metadata and messages are kept as
they are: change them in the file, or in Bruno. A gRPC request in a YAML
collection can be sent from the app but not saved from it yet.

## In .http files

JetBrains' form: `GRPC`, then the server, the service and the method.

```http
# @proto protos/helloworld.proto
# @assert res.body.message eq Hello Ada
GRPC localhost:50051/helloworld.Greeter/SayHello
x-request-id: 42

{
  "name": "Ada"
}
```

- The headers are the call's metadata, and the body is the message.
- For a method that takes a stream, put a line of `===` between the
  messages.
- `# @proto file` names the `.proto` file, from the `.http` file's
  folder. This comment is Hermetic's own; with none, the server is asked.
- `# @receive 2` and `# @wait_ms 10000` work as `receive` and `wait_ms`
  do above.
- Use `grpcs://host/...` for a server with TLS.

## What doesn't work with gRPC

- **Recordings** work: `--cassette` records a call's answer and plays it
  back. But [`hermetic mock`](suites.md) answers HTTP only, so it can't
  stand in for a gRPC server.
- **API docs and contracts** ([api-docs.md](api-docs.md), `--contract`)
  are OpenAPI, which doesn't describe gRPC. gRPC calls are left out of
  the docs and are not checked against a contract; the `.proto` file is
  their description.
- **Compressed messages**: Hermetic asks the server not to compress its
  answers, and sends its own as they are.
- **gRPC-Web** (gRPC through a browser proxy) is a different protocol
  and isn't spoken.
- Client certificates (mutual TLS).
