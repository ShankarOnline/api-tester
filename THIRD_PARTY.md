# Third-party code in Hermetic

Hermetic is licensed under the [GNU General Public License, version 3 or
later](LICENSE) (see [COPYING.md](COPYING.md)). Some of its code is
ported from other open-source projects; that code is distributed under
Hermetic's licence as part of Hermetic, and its original copyright and
licence notices are kept here and at the top of each ported file.

## Bruno

<https://github.com/usebruno/bruno>, ported from commit `f2fe06b`.

| Hermetic file | Ported from |
| --- | --- |
| `src/bru.rs` | `packages/bruno-lang/v2/src` (`bruToJson.js`, `envToJson.js`, `jsonToBru.js`, `utils.js`): reading and writing `.bru` files |
| `src/assert.rs` | `packages/bruno-js/src/runtime/assert-runtime.js` and `packages/bruno-js/src/utils.js`: assertion operators and how values are read |
| `src/bruno.rs` | Bruno's collection layout and rules (`bruno.json`, `collection.bru`, `folder.bru`, `environments/`, `.env`, inherited headers, auth and variables) |
| `src/bruno_edit.rs` | `packages/bruno-lang/v2/src/jsonToBru.js`: which blocks a request has and the order Bruno writes them in |
| `src/query.rs`, and `res(...)` in `src/script.rs` | `packages/bruno-query/src/index.ts`: the response query (`..`, `[n]`, `[?]`) |
| `src/opencollection.rs` | `packages/bruno-filestore/src/formats/yml` (`parseItem.ts`, `parseFolder.ts`, `parseCollection.ts`, `parseEnvironment.ts`, `items/`, `common/`, and the `stringify*.ts` files): reading and writing OpenCollection YAML |
| `src/yaml_out.rs` | `packages/bruno-filestore/src/formats/yml/utils.ts` (`stringifyYml`): YAML written as Bruno writes it, following the defaults of the [`yaml`](https://github.com/eemeli/yaml) package (ISC License) |

```text
MIT License

Copyright (c) 2022 Anoop M D, Anusree P S and Contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## REST Client

<https://github.com/Huachao/vscode-restclient>, read at commit `0773d56`.
`src/http_file.rs` follows its `.http` parser (`src/utils/selector.ts`,
`httpRequestParser.ts`, `requestParserUtil.ts`, `common/constants.ts`):
how requests, metadata comments, file variables, query lines, bodies, form
and GraphQL bodies are read. `src/dynamic.rs` follows its system variables
(`httpVariableProviders/systemVariableProvider.ts`), and request variables
follow `requestVariableCacheValueProcessor.ts`.

```text
MIT License

Copyright (c) 2016 - present Huachao Mao

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## HTTP Request in Editor Specification

<https://github.com/JetBrains/http-request-in-editor-spec>, by JetBrains,
licensed under [Creative Commons Attribution 4.0 International](https://creativecommons.org/licenses/by/4.0/).
`src/http_file.rs` reads `.http` files as this specification describes
them: request separators and their text, request lines with optional
method and version, indented query lines, input file references, response
handlers and response references. No text from it is copied into Hermetic.

## yaml

<https://github.com/eemeli/yaml>: `src/yaml_out.rs` follows how this
package writes strings (when text may be plain, how it is quoted, and `|`
blocks), including its plain-text test pattern, so Hermetic writes YAML as
Bruno does.

```text
Copyright Eemeli Aro <eemeli@gmail.com>

Permission to use, copy, modify, and/or distribute this software for any purpose
with or without fee is hereby granted, provided that the above copyright notice
and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES WITH
REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF MERCHANTABILITY AND
FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT,
INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS
OF USE, DATA OR PROFITS, WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER
TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF
THIS SOFTWARE.
```

## QuickJS-NG (through rquickjs)

<https://github.com/quickjs-ng/quickjs> is the JavaScript engine that runs
scripts (see [docs/scripts.md](docs/scripts.md)). It is compiled into
Hermetic by the [rquickjs](https://github.com/DelSkayn/rquickjs) crate
(MIT). The names of the objects scripts use (`bru`, `req`, `res`) follow
Bruno's `bruno-js` package (MIT, above).

```text
The MIT License (MIT)

Copyright (c) 2017-2026 Fabrice Bellard
Copyright (c) 2017-2024 Charlie Gordon
Copyright (c) 2023-2026 Ben Noordhuis
Copyright (c) 2023-2026 Saúl Ibarra Corretgé

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL
THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

## CodeMirror

<https://codemirror.net> is the text editor in the app's **Editor**
screen, with its language packages (`@codemirror/language-data` and the
packages it loads) and the One Dark theme, all under the MIT License:

```text
MIT License

Copyright (C) 2018-2021 by Marijn Haverbeke <marijn@haverbeke.berlin> and others

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```
