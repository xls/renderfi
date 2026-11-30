#!/bin/sh
# Build the website (www.renderfi.com): the landing page of site/ and every
# app of site/apps.txt for the web, under demos/.
#
#   scripts/build_pages.sh              # every app of the list
#   scripts/build_pages.sh showcase     # only these apps (folders of the list)
#   scripts/build_pages.sh --site-only  # only the pages; the apps of an
#                                       # earlier build (out/web) stay
#   python3 scripts/serve_web.py out/pages   # then open http://localhost:8000/
#
# Writes out/pages/ with:
#   index.html, style.css, CNAME   the landing page (site/, by site/build.py)
#   images/                        the pictures of docs/images
#   demos/index.html               the demos page, a card per app
#   demos/<folder>/                each app as scripts/build_web.sh builds it
#
# An app marked "required" in the list must build, or the script fails. An
# app marked "optional" that does not build is left out, with a warning.
# The workflow .github/workflows/web-demos.yml runs this script and puts
# out/pages on GitHub Pages, so a local build is the same as the site.
#
# It needs what scripts/build_web.sh needs (a Rust toolchain with the
# wasm32-unknown-unknown target; wasm-opt when installed) and python3.
# It does not need fatmap (the CPU renderer): the web build has no CPU
# renderer.
set -e
cd "$(dirname "$0")/.."
python=$(command -v python3 || command -v python || true)
[ -n "$python" ] || { echo "build_pages: python3 is missing" >&2; exit 1; }

list=out/pages-apps.txt
mkdir -p out/web
"$python" site/build.py list > "$list"

skipped=
site_only=
[ "$1" = --site-only ] && site_only=1
while read -r folder package need; do
    [ -z "$site_only" ] || continue
    if [ $# -gt 0 ]; then
        case " $* " in *" $folder "*) ;; *) continue ;; esac
    fi
    echo "== $folder ($package, $need)"
    # (an old build must not stand in for a failed one)
    rm -rf "out/web/$folder"
    log=out/web/$folder.build.log
    if RF_WEB_NAME=$folder scripts/build_web.sh "$package" "$package" > "$log" 2>&1 < /dev/null; then
        tail -n 2 "$log" | head -n 1
    elif [ "$need" = optional ]; then
        rm -rf "out/web/$folder"
        tail -n 20 "$log"
        echo "build_pages: $folder does not build; it is left out of the site (log: $log)"
        [ -n "$GITHUB_ACTIONS" ] && echo "::warning title=build_pages::$folder does not build for the web; it is left out of the site"
        skipped="$skipped $folder"
    else
        cat "$log"
        echo "build_pages: $folder does not build (log: $log)" >&2
        exit 1
    fi
done < "$list"
rm -f "$list"

"$python" site/build.py make out/web out/pages
[ -z "$skipped" ] || echo "build_pages: left out:$skipped"
echo "build_pages: python3 scripts/serve_web.py out/pages   # then open http://localhost:8000/"
