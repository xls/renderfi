#!/bin/sh
# Sign an .rfb asset bundle with an Ed25519 key, so an app that embeds the
# public key loads only bundles you signed (docs/security.md).
#
#   scripts/sign_bundle.sh keygen <name>            makes <name>.key and <name>.pub
#   scripts/sign_bundle.sh <file.rfb> <name.key>    signs the file in place
#   scripts/sign_bundle.sh verify <file.rfb> <name.pub>
#
# Keep <name>.key secret: out of the app and out of version control.
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
tool() {
    CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}" cargo run -q --release --manifest-path "$root/Cargo.toml" -p rf-bundle -- "$@"
}
case "${1:-}" in
    keygen)
        [ $# -eq 2 ] || { echo "usage: $0 keygen <name>" >&2; exit 2; }
        tool keygen -o "$2"
        ;;
    verify)
        [ $# -eq 3 ] || { echo "usage: $0 verify <file.rfb> <name.pub>" >&2; exit 2; }
        tool verify "$2" --pub "$3"
        ;;
    "" | -h | --help)
        sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'
        ;;
    *)
        [ $# -eq 2 ] || { echo "usage: $0 <file.rfb> <name.key>" >&2; exit 2; }
        tool sign "$1" --key "$2"
        echo "signed $1"
        ;;
esac
