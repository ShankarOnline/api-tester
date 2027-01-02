# The User guide's practice files

The [User guide](../../docs/user-guide.md) uses a small practice API, the
Tea shop, that runs on your own computer. Nothing here uses the internet.

- `tea-shop.yaml`: the API, described in OpenAPI. Start it with
  `hermetic mock samples/guide/tea-shop.yaml` (it listens on
  `http://127.0.0.1:4010`).
- `tea-shop/`: a Hermetic collection of requests for it. Open the folder
  on the app's Collections screen, or run it with
  `hermetic test samples/guide/tea-shop`.

## The guide's pictures

The screenshots in `docs/images` are of the desktop app itself, 1120 by
720, with the Tea shop mock running, the `tea-shop` collection open and
`tea-shop.yaml` imported. To take one again, do the step the guide
describes and capture the app's window; make the PNG small (`pngquant
256`, then `oxipng -o max --strip all`), keep its file name, and it is
compiled in with the page. A new picture is also added to `PICTURES` in
`src/manual.rs`; a test fails if the list, the folders and the pages
disagree.

The diagrams in `docs/diagrams` are drawn from the `.puml` files there by
`docs/diagrams/render.sh`. The three `uml-` diagrams (for
[Diagrams of your API](../../docs/uml.md)) are drawn by Hermetic itself
from the `tea-shop` collection, with the mock running:
`hermetic uml samples/guide/tea-shop`; the script says how to copy them
in.
