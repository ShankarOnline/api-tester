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
set -euo pipefail
cd "$(dirname "$0")"
if command -v plantuml >/dev/null; then
  plantuml -tsvg -nometadata ./*.puml
else
  nix shell --inputs-from ../.. nixpkgs#plantuml -c plantuml -tsvg -nometadata ./*.puml
fi
ls -l ./*.svg
