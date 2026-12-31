# Third-party code in Hermetic

Hermetic is licensed under the [Apache License 2.0](LICENSE). Some of its
code is ported from other open-source projects; that code is distributed
under Apache-2.0 as part of Hermetic, and its original copyright and
licence notices are kept here and at the top of each ported file.

## Bruno

<https://github.com/usebruno/bruno>, ported from commit `f2fe06b`.

| Hermetic file | Ported from |
| --- | --- |
| `src/bru.rs` | `packages/bruno-lang/v2/src` (`bruToJson.js`, `envToJson.js`, `jsonToBru.js`, `utils.js`): reading and writing `.bru` files |
| `src/assert.rs` | `packages/bruno-js/src/runtime/assert-runtime.js` and `packages/bruno-js/src/utils.js`: assertion operators and how values are read |
| `src/bruno.rs` | Bruno's collection layout and rules (`bruno.json`, `collection.bru`, `folder.bru`, `environments/`, `.env`, inherited headers, auth and variables) |
| `src/bruno_edit.rs` | `packages/bruno-lang/v2/src/jsonToBru.js`: which blocks a request has and the order Bruno writes them in |
| `src/opencollection.rs` | `packages/bruno-filestore/src/formats/yml` (`parseItem.ts`, `parseFolder.ts`, `parseCollection.ts`, `parseEnvironment.ts`, `items/`, `common/`): reading OpenCollection YAML |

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
