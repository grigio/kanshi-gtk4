#!/bin/sh
# Refresh the POT template from the tr! call sites, then merge it into every
# catalog. Compiling the catalogs needs no gettext tools (build.rs reads PO
# files directly); this script is only for maintainers and translators.
#
# Usage: i18n/update.sh [locale ...]
#        i18n/update.sh it
#        i18n/update.sh            # just refresh the existing catalogs
set -eu

cd "$(dirname "$0")/.."

POT=i18n/kanshi-gtk4.pot
VERSION=$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' Cargo.toml | head -n 1)

find src -name '*.rs' -print0 | sort -z | xargs -0 \
    xgettext --force-po --language=Rust --from-code=UTF-8 \
    --keyword='tr!' \
    --copyright-holder='grigio' \
    --msgid-bugs-address='https://github.com/grigio/kanshi-gtk4/issues' \
    --package-name='kanshi-gtk4' --package-version="$VERSION" \
    -o "$POT"

for locale in "$@"; do
    po="i18n/$locale.po"
    if [ ! -f "$po" ]; then
        msginit --no-translator --locale="$locale" --input="$POT" --output="$po"
    fi
done

for po in i18n/*.po; do
    [ -f "$po" ] || continue
    msgmerge --quiet --update --backup=none "$po" "$POT"
done
