#!/bin/sh
# Design-kit check (docs/DESIGN.md): counts literal radii, paddings, gaps, colour triples and
# icon sizes outside the kit (crates/kestrel-kit), and literal numbers given to the core's own measures
# (`El::{h, w, min_w, size, gap, padding, pad}`) and raw text runs, which the kit's types replace
# (DESIGN-SYSTEM §16; clippy.toml's lint forbids them outright in each file moved onto the kit).
# A count above the baseline fails; lower is progress (update the baseline with
# `tools/lint/tokens.sh --update` once panels have moved onto the kit).
set -e
cd "$(dirname "$0")/../.."
# The shell and its surfaces (crates/kestrel-surfaces): everything outside the kit and the core.
files=$(find src crates/kestrel-surfaces/src -name '*.rs')
count() { grep -hoE -e "$1" $files | wc -l | tr -d ' '; }
# A pill is `tok::FULL`: a radius made as half a height (`radius(h / 2.0)`) counts as a literal
# one (it skipped the token and the corner rules, unseen by this count: QA 2026-12-05).
radius=$(count '\.radius\([0-9][0-9.]*\)|rounded\([0-9][0-9.]*\)|\.radius\([^()]* / *2\.0\)')
padding=$(count '\.padding\((\[[0-9][0-9., ]*\]|[0-9][0-9.]*)\)')
spacing=$(count '\.spacing\([0-9][0-9.]*\)')
gaps=$(count 'Space::new\(\)\.(height|width)\([0-9][0-9.]*\)')
alphas=$(count 'ink\.scale_alpha\(0\.[0-9]+')
edges=$(count '(top|right|bottom|left): [0-9][0-9.]*,')
colors=$(count '\.colors\(')
icons=$(count '\b(icon|tray_icon_at)\([^;]*, [0-9]+\.[0-9]+[,)]')
heights=$(count '\.h\([^()]*\b[0-9]+\.[0-9]+')
widths=$(count '\.(w|min_w)\([^()]*\b[0-9]+\.[0-9]+')
sizes=$(count '\.size\([^()]*\b[0-9]+\.[0-9]+')
core_gaps=$(count '\.gap\([^()]*\b[0-9]+\.[0-9]+')
core_pads=$(count '\.(padding|pad)\([^()]*\b[0-9]+\.[0-9]+')
raw_text=$(count 'TextRun::new\(')
now="radius $radius
padding $padding
spacing $spacing
edges $edges
alphas $alphas
gaps $gaps
colors $colors
icons $icons
heights $heights
widths $widths
sizes $sizes
core_gaps $core_gaps
core_pads $core_pads
raw_text $raw_text"
base=tools/lint/tokens.baseline
if [ "$1" = "--update" ]; then
    echo "$now" >"$base"
    echo "$now"
    exit 0
fi
fail=0
echo "$now" | while read -r k v; do
    b=$(awk -v k="$k" '$1 == k { print $2 }' "$base")
    if [ "$v" -gt "$b" ]; then
        echo "design kit: $v literal $k (baseline $b). Use theme::tok and ui::control::Kind instead (docs/DESIGN.md)." >&2
        exit 1
    fi
done || fail=1
exit $fail
