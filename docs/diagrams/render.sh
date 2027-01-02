#!/usr/bin/env bash
# Draws the handbook's diagrams again: each NAME.puml here (PlantUML text)
# becomes NAME.svg beside it. Both are kept in git; the .svg files are
# compiled into the program (see PICTURES in src/manual.rs), so run this
# after changing a .puml file and commit both.
#
#   docs/diagrams/render.sh
#
# PlantUML comes from the flake's pinned nixpkgs, so the drawing is the
# same on every machine. Without Nix: plantuml -tsvg -nometadata *.puml
#
# The uml-*.puml files are left alone: Hermetic draws those pictures
# itself, from the Tea shop collection (docs/uml.md says how):
#
#   hermetic mock samples/guide/tea-shop.yaml &
#   hermetic uml samples/guide/tea-shop --out /tmp/tea --format svg,plantuml
#   for d in sequence classes components; do
#     cp /tmp/tea/$d.svg uml-$d.svg; cp /tmp/tea/$d.puml uml-$d.puml
#   done
set -euo pipefail
cd "$(dirname "$0")"
# Every .puml here but the uml- ones.
files=()
for f in ./*.puml; do
  case "$f" in
    ./uml-*) ;;
    *) files+=("$f") ;;
  esac
done
if command -v plantuml >/dev/null; then
  plantuml -tsvg -nometadata "${files[@]}"
else
  nix shell --inputs-from ../.. nixpkgs#plantuml -c plantuml -tsvg -nometadata "${files[@]}"
fi
ls -l ./*.svg
