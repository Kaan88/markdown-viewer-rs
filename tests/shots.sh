#!/usr/bin/env bash
# Renders mdview's screenshot set with --shot into the directory given as the only argument.
# The no-pixel-change check for a refactor or a pin move: run it before and after into two
# directories and compare, every PNG must be byte-identical.
#
#   tests/shots.sh target/shots/base      # before the change
#   tests/shots.sh target/shots/final     # after it
#   for f in target/shots/base/*.png; do cmp "$f" target/shots/final/$(basename "$f"); done
#
# Needs a release build of mdview and its sibling mdview-engine. Normal shots use --no-session;
# six settings shots read deliberately seeded scratch profiles. Set MDVIEW_SHOTS_NO_SESSION=1
# to skip those six when every launch must use --no-session. No shot needs the network.

set -euo pipefail

out="${1:?usage: tests/shots.sh <output-dir>}"
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
source "$root/tests/scratch-profile.sh"
nl="$root/target/shots-notes"
if [[ -e "$nl" || -L "$nl" ]]; then
    echo "shots: $nl already exists; remove it after confirming no shot run is active" >&2
    exit 2
fi
if windows_host; then
    exe="${MDVIEW_EXE:-target/release/mdview.exe}"
else
    exe="${MDVIEW_EXE:-target/release/mdview}"
fi
[ -x "$exe" ] || { echo "shots: no executable for this host (set MDVIEW_EXE)" >&2; exit 2; }
if ! windows_host; then
    magic="$(head -c 2 "$exe")" || { echo "shots: cannot inspect viewer executable" >&2; exit 2; }
    if [[ "$exe" = *.[eE][xX][eE] || "$magic" = MZ ]]; then
        echo "shots: refusing to launch a Windows viewer without Windows profile isolation" >&2
        exit 2
    fi
fi
fx="fixtures"
mkdir -p "$out"

# Even --no-session checks for pending crash reports. Never inherit a viewer or editor profile
# or an engine override; these shots exercise the engine shipped beside the viewer.
profile="$(mktemp -d)"
notes_scratch=
trap 'rm -rf "$profile"; if [ -n "$notes_scratch" ]; then rm -rf "$notes_scratch"; fi' EXIT
scratch_profile "$profile"

shot() {
    local name="$1"
    shift
    # The scale is pinned, so the system's display scale cannot change the pictures; a shot
    # that asks for its own --scale comes later on the line and wins.
    "$exe" --behind --no-session --scale 1.0 --shot "$out/$name.png" "$@"
}

# Both themes.
shot showcase-light --light --size 1280x800 "$fx/showcase.md"
shot showcase-dark --dark --size 1280x800 "$fx/showcase.md"
shot everything-light --light --size 1280x800 "$fx/everything.md"
shot everything-dark --dark --size 1280x800 "$fx/everything.md"
shot tables-light --light "$fx/tables.md"
shot emoji-light --light --size 900x700 "$fx/emoji.md"
# Italic in faces with no italic of their own (CJK, Arabic, symbols): synthesised slant (toolkit #238).
shot italic-light --light --size 900x600 "$fx/italic.md"
shot italic-dark --dark --size 900x600 "$fx/italic.md"
shot math-dark --dark "$fx/math.md"
shot diagrams-light --light --size 1280x1000 "$fx/diagrams.md"
shot html-extras-dark --dark "$fx/html-extras.md"
shot floats-light --light "$fx/floats.md"
shot formats-light --light "$fx/formats.md"
shot images-dark --dark "$fx/images.md"
shot scrolled --light --scroll 900 "$fx/showcase.md"

# The empty state.
shot empty-light --light
shot empty-dark --dark

# Every menu, in both themes where it matters; `cascade` is Open recent beside the main menu.
shot menu-main-light --light --menu main "$fx/showcase.md"
shot menu-main-dark --dark --menu main "$fx/showcase.md"
shot menu-main-contrast-light --light --menu main --menu-contrast "$fx/showcase.md"
shot menu-main-contrast-dark --dark --menu main --menu-contrast "$fx/showcase.md"
shot menu-main-unjoined-light --light --size 1000x320 --menu main "$fx/showcase.md"
shot menu-main-unjoined-dark --dark --size 1000x320 --menu main "$fx/showcase.md"
shot menu-main-keys --light --menu main-keys "$fx/showcase.md"
shot menu-recent --light --menu recent "$fx/showcase.md" "$fx/tables.md" "$fx/math.md"
shot menu-recent-dark --dark --menu recent "$fx/showcase.md" "$fx/tables.md" "$fx/math.md"
shot menu-recent-contrast-light --light --menu recent --menu-contrast "$fx/showcase.md" "$fx/tables.md"
shot menu-recent-contrast-dark --dark --menu recent --menu-contrast "$fx/showcase.md" "$fx/tables.md"
shot menu-cascade-light --light --menu cascade "$fx/showcase.md" "$fx/tables.md"
shot menu-cascade-dark --dark --menu cascade "$fx/showcase.md" "$fx/tables.md"
shot menu-tab --dark --menu tab "$fx/showcase.md" "$fx/tables.md"
shot menu-tab-light --light --menu tab "$fx/showcase.md" "$fx/tables.md"
shot menu-page --light --menu page "$fx/showcase.md"
shot menu-find --light --find the --menu find "$fx/showcase.md"
# Menus are frosted (toolkit #349): the page's context menu over a heading and a table, the text
# under it blurred and tinted, in both themes.
shot menu-frosted-light --light --size 1000x700 --menu page "$fx/everything.md"
shot menu-frosted-dark --dark --size 1000x700 --menu page "$fx/everything.md"
# The joined main menu 21 ms into its fade-in. The tab and menu fade in place together.
shot menu-main-fading-light --light --menu main --menu-at 21 "$fx/showcase.md"
shot menu-main-fading-dark --dark --menu main --menu-at 21 "$fx/showcase.md"
shot menu-main-pointer-hover-light --light --menu main --menu-hover-at 16 "$fx/showcase.md"
shot menu-main-pointer-hover-dark --dark --menu main --menu-hover-at 16 "$fx/showcase.md"

# Toasts: one at rest; one 50 ms into its entrance (part way in, below its place); a second
# one pushed 200 ms in: the first has lifted out of its way (167 ms) and the second is coming
# in under it, since a new toast waits for the lift (the owner's choice).
shot toast-light --light --toast "Copied" "$fx/showcase.md"
shot toast-dark --dark --toast "Copied" "$fx/showcase.md"
shot toast-rising-light --light --toast "Copied" --motion-at 50 "$fx/showcase.md"
shot toast-rising-dark --dark --toast "Copied" --motion-at 50 "$fx/showcase.md"
shot toasts-stacking-light --light --toast "Copied" --toast "Link copied" --motion-at 200 "$fx/showcase.md"
shot toasts-stacking-dark --dark --toast "Copied" --toast "Link copied" --motion-at 200 "$fx/showcase.md"
shot toasts-stacked-light --light --toast "Copied" --toast "Link copied" "$fx/showcase.md"
# Three toasts in a short window: the one that would reach above the page is left out.
shot toasts-short-light --light --size 520x220 --toast "Copied" --toast "Link copied" --toast "Code copied" "$fx/showcase.md"
shot toasts-short-dark --dark --size 520x220 --toast "Copied" --toast "Link copied" --toast "Code copied" "$fx/showcase.md"
# The toolkit's toast (overlay::Toast): a tick on a copy, a warning on a link that could not be
# opened, and the link after an export ("Show in folder") and after adding to the library ("Open").
shot toast-done-light --light --toast "Copied" --toast-kind done "$fx/showcase.md"
shot toast-done-dark --dark --toast "Copied" --toast-kind done "$fx/showcase.md"
shot toast-warn-light --light --toast "Could not open https://example.com/a-page" --toast-kind warn "$fx/showcase.md"
shot toast-warn-dark --dark --toast "Could not open https://example.com/a-page" --toast-kind warn "$fx/showcase.md"
shot toast-export-light --light --toast "Exported to showcase.html" --toast-kind export "$fx/showcase.md"
shot toast-export-dark --dark --toast "Exported to showcase.html" --toast-kind export "$fx/showcase.md"
shot toast-library-light --light --toast "“Showcase” is in Reading now." --toast-kind library "$fx/showcase.md"
shot toast-library-dark --dark --toast "“Showcase” is in Reading now." --toast-kind library "$fx/showcase.md"
for theme in light dark; do
    shot "toast-library-busy-$theme" --"$theme" --toast-kind warn \
        --toast "The notes library is busy. Try again in a moment." "$fx/showcase.md"
    shot "toast-open-log-busy-$theme" --"$theme" --toast-kind warn \
        --toast "The notes library is busy. This open was not logged." "$fx/showcase.md"
    shot "toast-listing-copy-$theme" --"$theme" --toast-kind warn \
        --toast "Added to Work.md. Could not remove the original from Personal.md. Check both groups." "$fx/showcase.md"
done
# A tab whose file is still being read on the worker: its name on the tab, its page empty.
shot loading-light --light --size 1280x800 --loading "$fx/showcase.md"
shot loading-dark --dark --size 1280x800 --loading "$fx/showcase.md"

# Every dialog.
shot dialog-about-dark --dark --dialog about "$fx/showcase.md"
shot dialog-about-light --light --dialog about "$fx/showcase.md"
shot dialog-shortcuts --light --dialog shortcuts "$fx/showcase.md"
shot dialog-recent --dark --dialog recent "$fx/showcase.md" "$fx/tables.md" "$fx/math.md"
shot dialog-edit --light --dialog edit "$fx/showcase.md"

shot dialog-settings-light --light --dialog settings "$fx/showcase.md"
shot dialog-settings-dark --dark --dialog settings "$fx/showcase.md"
shot dialog-settings-scale-150 --light --scale 1.5 --dialog settings "$fx/showcase.md"
shot dialog-settings-min-dark --dark --size 520x360 --dialog settings "$fx/showcase.md"
shot dialog-settings-640 --light --size 640x800 --dialog settings "$fx/showcase.md"
# The Settings dialog opening: 67 ms into the menus' 117 ms, the dim and the card fading in as
# one thing over the window it was opened on.
for theme in light dark; do
    shot "dialog-settings-opening-$theme" --"$theme" --dialog settings --motion-at 67 "$fx/showcase.md"
done
# The Window backdrop row (offered on Windows) with a choice made. A shot has no window, so
# there is no backdrop to show: the chrome is the flat colours.
shot dialog-settings-backdrop --dark --backdrop mica --dialog settings "$fx/showcase.md"
# A light/dark change: 85 ms into its 170 ms crossfade, the window between the two palettes.
# The first 16 ms shot frame starts the fade, so its clock reads 101 ms at the midpoint.
shot theme-fading-dark --light --theme-flip dark --motion-at 101 "$fx/showcase.md"
shot theme-fading-light --dark --theme-flip light --motion-at 101 "$fx/showcase.md"
# No explicit theme: the Theme row stays on System while the simulated desktop flips.
shot theme-fading-settings-dark --theme-flip dark --motion-at 101 --dialog settings "$fx/showcase.md"
shot theme-fading-settings-light --theme-flip light --motion-at 101 --dialog settings "$fx/showcase.md"
# A switch of the settings dialog (Reading, "Tick task boxes without asking") turned with Space:
# 67 ms into its slide, the knob part way and its fill coming in; and at rest once turned.
for theme in light dark; do
    shot "settings-switch-sliding-$theme" --"$theme" --dialog settings --flip-setting 5 --motion-at 67 "$fx/showcase.md"
done
shot settings-switch-turned-light --light --dialog settings --flip-setting 5 "$fx/showcase.md"
# The Appearance page with the keyboard in the "Page font" box (id 10, empty, placeholder
# "Default"): the toolkit's focus look of a settings text row, in both themes.
shot settings-font-focus-light --light --dialog settings --focus-setting 10 "$fx/showcase.md"
shot settings-font-focus-dark --dark --dialog settings --focus-setting 10 "$fx/showcase.md"
# The Reading page's "Load images from this PC or local network" (id 36, off by default: the
# settings-reading-* shots show it off) turned on, in both themes and at the smallest size.
for theme in light dark; do
    shot "settings-local-images-on-$theme" --"$theme" --dialog settings --settings-section reading --flip-setting 36 "$fx/showcase.md"
done
shot settings-local-images-on-min-dark --dark --size 520x360 --dialog settings --settings-section reading --flip-setting 36 "$fx/showcase.md"
# The Appearance page with "Animations" turned off, from a scratch settings file, at the
# smallest size in both themes.
still="$profile/still"
mkdir -p "$still"
printf '[mdview]
motion=0
' >"$still/settings.ini"
for theme in light dark; do
    if [ "${MDVIEW_SHOTS_NO_SESSION:-0}" = 1 ]; then continue; fi
    MDVIEW_SETTINGS="$still/settings.ini" "$exe" --behind --scale 1.0 --shot "$out/settings-appearance-motion-off-min-$theme.png"         --"$theme" --size 520x360 --dialog settings --settings-section appearance "$fx/showcase.md"
done
rm -rf "$still"
# Settings, every page at the default size and the smallest, in both themes. "tabs-on" is the
# Tabs page with the brief-tab rule on (its seconds enabled), read from a scratch settings file
# (a shot reads one named by MDVIEW_SETTINGS and never the user's); "tabs" is the rule off.
brief="$profile/brief"
mkdir -p "$brief"
printf '[mdview]\nskip_brief=1\n' >"$brief/settings.ini"
for page in appearance reading tabs updates tabs-on; do
    section="${page%-on}"
    for theme in light dark; do
        for size in default min; do
            suffix="-$theme"
            dims="1280x800"
            if [ "$size" = min ]; then
                suffix="-min-$theme"
                dims="520x360"
            fi
            args=(--"$theme" --size "$dims" --dialog settings --settings-section "$section" "$fx/showcase.md")
            if [ "$page" = tabs-on ]; then
                if [ "${MDVIEW_SHOTS_NO_SESSION:-0}" = 1 ]; then continue; fi
                MDVIEW_SETTINGS="$brief/settings.ini" "$exe" --behind --scale 1.0 --shot "$out/settings-$page$suffix.png" "${args[@]}"
            else
                shot "settings-$page$suffix" "${args[@]}"
            fi
        done
    done
done
rm -rf "$brief"


# The command palette: tabs and recent files, commands by prefix, headings by prefix.
shot palette-empty-light --light --palette "" "$fx/showcase.md" "$fx/tables.md" "$fx/math.md"
shot palette-empty-dark --dark --palette "" "$fx/showcase.md" "$fx/tables.md" "$fx/math.md"
# The query box's edit menu (Shift+F10), over the card and past it.
shot palette-field-menu-light --light --palette "heading" --field-menu "$fx/showcase.md"
shot palette-field-menu-dark --dark --palette "heading" --field-menu "$fx/showcase.md"
# 41 ms into its fade-in (about half there, a few px below its place); --motion-at starts the
# clock before its first frame, which a still run would draw in place at once.
shot palette-rising-light --light --palette "" --motion-at 41 "$fx/showcase.md" "$fx/tables.md" "$fx/math.md"
shot palette-rising-dark --dark --palette "" --motion-at 41 "$fx/showcase.md" "$fx/tables.md" "$fx/math.md"
shot palette-commands-light --light --palette ">zoom" "$fx/showcase.md"
shot palette-commands-dark --dark --palette ">zoom" "$fx/showcase.md"
shot palette-history-light --light --palette ">back" "$fx/showcase.md"
shot palette-export-light --light --palette ">export" "$fx/showcase.md"
shot palette-print-dark --dark --palette ">print" "$fx/showcase.md"
shot palette-headings-light --light --palette "#" "$fx/showcase.md"
shot palette-headings-dark --dark --palette "#" "$fx/showcase.md"

# Find in folder: results by file with the matches marked; nothing found.
shot folder-search-light --light --files --folder "$fx" --folder-search "table" "$fx/showcase.md"
shot folder-search-dark --dark --files --folder "$fx" --folder-search "table" "$fx/showcase.md"
shot folder-search-none-light --light --files --folder "$fx" --folder-search "zzzqq" "$fx/showcase.md"

# Panes, find, focus mode, tabs.
shot files-pane --light --files --folder "$fx" "$fx/showcase.md"
shot files-pane-dark --dark --files --folder "$fx/wiki" "$fx/linked.md"
# A folder's chevron turning as it opens, 67 ms into the turn (about a third of the way round),
# and the folder open at rest.
shot files-turning-light --light --files --folder "$fx" --turn wiki --motion-at 67 "$fx/showcase.md"
shot files-turning-dark --dark --files --folder "$fx" --turn wiki --motion-at 67 "$fx/showcase.md"
shot files-turned-light --light --files --folder "$fx" --turn wiki "$fx/showcase.md"
shot outline-pane --light --outline "$fx/showcase.md"
shot outline-pane-dark --dark --outline "$fx/everything.md"
shot outline-focus --light --outline --outline-focus 3 "$fx/showcase.md"
shot both-panes --light --files --outline --folder "$fx" "$fx/showcase.md"
shot find-light --light --find the "$fx/showcase.md"
shot find-dark --dark --find table "$fx/tables.md"
shot find-none --light --find zzzqqq "$fx/showcase.md"
shot focus-mode --light --focus-mode "$fx/showcase.md"
shot focus-mode-dark --dark --focus-mode "$fx/everything.md"
shot tabs --dark "$fx/showcase.md" "$fx/tables.md" "$fx/math.md" "$fx/formats.md" "$fx/floats.md"

# Page widths, window sizes, zoom.
shot width-narrow --light --page-width narrow "$fx/showcase.md"
shot width-wide --light --page-width wide "$fx/showcase.md"
shot width-full --dark --page-width full "$fx/showcase.md"
shot small --light --size 700x600 "$fx/showcase.md"
shot zoom-150 --light --zoom 150 "$fx/showcase.md"

# Device scales.
shot scale-100 --light --scale 1.0 "$fx/showcase.md"
shot scale-150 --light --scale 1.5 "$fx/showcase.md"
shot scale-150-menu --dark --scale 1.5 --menu cascade "$fx/showcase.md" "$fx/tables.md"
shot scale-200 --light --scale 2.0 "$fx/showcase.md"
shot scale-200-dark --dark --scale 2.0 --focus-mode "$fx/showcase.md"

# Pointer positions: a title-bar button, a link in the text, a menu row, the page.
shot hover-titlebar --light --hover 1200,16 "$fx/showcase.md"
shot hover-open --light --hover 46,63 "$fx/showcase.md"
# The Open button's tip 41 ms into its fade-in (83 ms), once the pointer has rested.
for theme in light dark; do
    shot "tip-fading-$theme" --"$theme" --hover 46,63 --motion-at 41 "$fx/showcase.md"
done
shot hover-page --light --hover 640,300 "$fx/showcase.md"
shot hover-menu --light --menu main --hover 1100,120 "$fx/showcase.md"

# Hover cards: a footnote, a long footnote (cut), a heading of the page, a local file, in both
# themes; a web address keeps only its hint.
shot preview-footnote-light --light --size 1000x600 --hover 411,191 "$fx/previews.md"
shot preview-footnote-dark --dark --size 1000x600 --hover 411,191 "$fx/previews.md"
shot preview-footnote-long --light --size 1000x600 --hover 288,284 "$fx/previews.md"
shot preview-heading-light --light --size 1000x600 --hover 390,217 "$fx/previews.md"
shot preview-heading-dark --dark --size 1000x600 --hover 390,217 "$fx/previews.md"
shot preview-file-light --light --size 1000x600 --hover 800,217 "$fx/previews.md"
shot preview-file-dark --dark --size 1000x600 --hover 800,217 "$fx/previews.md"
shot preview-remote --light --size 1000x600 --hover 240,242 "$fx/previews.md"

# The update bar.
shot update-available --light --update-bar available "$fx/showcase.md"
# 67 ms into the bar's 117 ms slide: about 19 of its 34 px, the page under it.
# 21 ms into the bar's 117 ms slide: its label cut, the page under it.
shot update-rising-light --light --update-bar available --motion-at 21 "$fx/showcase.md"
shot update-rising-dark --dark --update-bar available --motion-at 21 "$fx/showcase.md"

# A window button's hover fill part way into its fade (it is quick), both themes.
shot title-hover-light --light --hover-close --motion-at 40 "$fx/showcase.md"
shot title-hover-dark --dark --hover-close --motion-at 40 "$fx/showcase.md"
shot update-installing --dark --update-bar installing "$fx/showcase.md"
shot update-installed --dark --update-bar installed
shot update-installed-plain --light --update-bar installed-plain

# A document mdedit previews before it has a file: a tab under the editor's name, live, with
# its images and links shown as missing; its tab menu (no path to copy or show) and its tooltip.
shot untitled-live --light --demo-untitled "$fx/images.md" "$fx/tables.md"
shot untitled-live-dark --dark --demo-untitled "$fx/showcase.md"
shot untitled-tab-menu --light --menu tab --demo-untitled "$fx/images.md" "$fx/tables.md"
shot untitled-tip --dark --hover 70,18 --demo-untitled "$fx/images.md"

# A menu taller than its window: kept below the title row, scrolling, and scrolled to its end.
shot menu-tall-main --light --size 1000x520 --menu main
shot menu-tall-main-end --light --size 1000x520 --menu main-end

# A page font. Only where the family is installed (fc-list lists it, so Windows skips these): a
# serif for the text, a monospace for code, with emoji and symbols still coming from the default
# stack, and the settings dialog showing both rows filled.
families="$(fc-list : family 2>/dev/null || true)"
if grep -qx "DejaVu Serif" <<<"$families"; then
    shot page-font-serif --light --page-font "DejaVu Serif" --code-font "DejaVu Sans Mono" "$fx/showcase.md"
    shot page-font-serif-dark --dark --page-font "DejaVu Serif" "$fx/everything.md"
    shot dialog-settings-fonts --light --page-font "DejaVu Serif" --code-font "DejaVu Sans Mono" --dialog settings "$fx/showcase.md"
fi
# An unknown family: the same page as the default, since the default stack stays behind it.
shot page-font-unknown --light --page-font "No Such Family Anywhere" --code-font "Nor This One" "$fx/showcase.md"

# The window as the client-drawn margin shows it (--frame): the shadow and the rounded corners over
# a flat backdrop, at scale 1 and 2 in both themes, and the other two choices of Window corners.
# The settings dialogs above show the row.
shot frame-round-light --light --size 520x360 --frame round "$fx/showcase.md"
shot frame-round-dark --dark --size 520x360 --frame round "$fx/showcase.md"
shot frame-round-light-2x --light --size 520x360 --scale 2 --frame round "$fx/showcase.md"
shot frame-round-dark-2x --dark --size 520x360 --scale 2 --frame round "$fx/showcase.md"
shot frame-small-light --light --size 520x360 --frame small "$fx/showcase.md"
shot frame-square-light --light --size 520x360 --frame square "$fx/showcase.md"
# The copy button of a code block: under the pointer in the block, with its tip on the button, and
# with its check mark after a copy.
shot code-copy-light --light --scroll 400 --hover 700,420 "$fx/showcase.md"
shot code-copy-tip-light --light --scroll 400 --hover 971,339 "$fx/showcase.md"
shot code-copy-done-dark --dark --scroll 400 --hover 971,339 --copied "$fx/showcase.md"
shot code-copy-dark --dark --scroll 1200 --hover 640,475 "$fx/showcase.md"
# Presentation mode: a slide, in both themes, and at a small and a large window.
shot present-title-light --light --present 1 "$fx/slides.md"
shot present-bullets-light --light --present 2 "$fx/slides.md"
shot present-bullets-dark --dark --present 2 "$fx/slides.md"
shot present-table-dark --dark --present 3 "$fx/slides.md"
shot present-small-light --light --size 700x500 --present 2 "$fx/slides.md"
shot present-large-dark --dark --size 1920x1080 --present 2 "$fx/slides.md"
shot present-scale-150 --light --scale 1.5 --present 3 "$fx/slides.md"
shot present-overview-dark --dark --present 3 --present-overview "$fx/slides.md"
shot present-overview-menu-light --light --present 3 --present-overview --field-menu "$fx/slides.md"
shot present-overview-menu-dark --dark --present 3 --present-overview --field-menu "$fx/slides.md"
shot present-select-light --light --present 2 --present-select "$fx/slides.md"

# The render gaps: markup in a wiki-link label and embeds, `<br clear>`, a table beside a float.
shot wiki-embeds-light --light --size 900x700 "$fx/wiki-embeds/Embeds.md"
shot floats-clear-light --light --size 900x700 "$fx/floats-clear.md"
shot floats-table-light --light --size 900x700 "$fx/floats-table.md"

# A large diagram opened at a reading size: as it opens (the first diagram of the fixture), the
# whole of it fitted, and zoomed in and panned; in both themes.
shot zoom-diagram-light --light --size 1280x800 --zoom-diagram 1 "$fx/wide-diagram.md"
shot zoom-diagram-dark --dark --size 1280x800 --zoom-diagram 1 "$fx/wide-diagram.md"
shot zoom-diagram-fit-light --light --size 1280x800 --zoom-diagram 1 --zoom-level 0.42 "$fx/wide-diagram.md"
shot zoom-diagram-fit-dark --dark --size 1280x800 --zoom-diagram 1 --zoom-level 0.42 "$fx/wide-diagram.md"
shot zoom-diagram-pan-light --light --size 1280x800 --zoom-diagram 1 --zoom-level 1.8 --zoom-pan -900,-500 "$fx/wide-diagram.md"
shot zoom-diagram-pan-dark --dark --size 1280x800 --zoom-diagram 1 --zoom-level 1.8 --zoom-pan -900,-500 "$fx/wide-diagram.md"
# At a device scale of 2 it opens at the same size against the page as at 1, each raster pixel on
# one device pixel (audit 4, E2: it opened at four times the page's size).
shot zoom-diagram-2x-light --light --scale 2.0 --size 1280x800 --zoom-diagram 1 "$fx/wide-diagram.md"
shot zoom-diagram-2x-dark --dark --scale 2.0 --size 1280x800 --zoom-diagram 1 "$fx/wide-diagram.md"

# Pictures in list items: the cap draws a wide screenshot no wider than the item's text, at
# most 400 px, its shape kept (the badge is smaller than the cap and unchanged); and the zoom
# view the click on the capped picture opens, the file whole.
shot list-picture-light --light --size 900x700 "$fx/list-pictures.md"
shot list-picture-dark --dark --size 900x700 "$fx/list-pictures.md"
shot list-picture-zoom-light --light --size 1280x800 --zoom-picture 1 "$fx/list-pictures.md"
shot list-picture-zoom-dark --dark --size 1280x800 --zoom-picture 1 "$fx/list-pictures.md"

# More HTML and notes: a wrapping ruby base, a figure with its margin, `<abbr title>` (and its hover card).
shot render-more-light --light --size 640x640 "$fx/render-more.md"
shot render-more-narrow-light --light --size 430x560 "$fx/render-more.md"
shot render-more-abbr-card --light --size 640x640 --hover 89,254 "$fx/render-more.md"

# The Notes face of the Files pane and "Add this file to the notes library…", on scratch copies
# of mdedit's settings and libraries (MDEDIT_SETTINGS names a settings file of mdedit's; a shot
# never reads the owner's). `notes-library` is the fixture; `one` lacks Work.md, `empty` has no
# library file, `nowhere` names a folder that is not there.
# The library-add dialog displays the path. Keep it stable between comparisons, but
# never reuse or remove a directory already present when this run reaches the notes.
mkdir -p "$root/target"
mkdir "$nl"
notes_scratch="$nl"
abs() { (cd "$1" && (pwd -W 2>/dev/null || pwd)); }
mkdir -p "$nl/full" "$nl/one" "$nl/empty" "$nl/small" "$nl/sorted"
cp -r "tests/notes-library/." "$nl/full/"
cp -r "tests/notes-library/." "$nl/one/"
rm -f "$nl/one/Work.md"
notes_settings() { # name library-folder
    mkdir -p "$nl/$1"
    printf '[preferences]\nlibrary_dir=%s\n' "$2" >"$nl/$1/settings.ini"
    echo "$nl/$1/settings.ini"
}
full="$(notes_settings s-full "$(abs "$nl/full")")"
one="$(notes_settings s-one "$(abs "$nl/one")")"
empty="$(notes_settings s-empty "$(abs "$nl/empty")")"
nowhere="$(notes_settings s-nowhere "$(abs "$nl")/not-made")"
# A copy with a sort chosen for it (`library.ini`): the sort menu's shot ticks "Last changed";
# the other shots keep the library as it reads with no such file (Manual).
sorted="$(abs "$nl/sorted")"
cp -r "$nl/full/." "$sorted/"
printf '[library]\nsort=changed\n' >"$sorted/library.ini"
# The age at a note row's end is the file's time against the run's now, so each note's file
# gets a fixed time, in the middle of a bucket of `fmt::age`, and the pane's shots draw the
# same words every run ("2 h", "3 d", "20 d", "1 mo", "2 y"; Roadmap "1 h", so the Last-changed
# pane leads with Work, the group with the newest note).
touch_at() { # Unix timestamp, file
    if [[ "$(uname -s)" == Darwin ]]; then
        # BSD touch's -d accepts an ISO date, not a Unix timestamp.
        local stamp
        stamp="$(date -u -r "$1" +%Y%m%d%H%M.%S)"
        TZ=UTC touch -t "$stamp" "$2"
    else
        touch -d "@$1" "$2"
    fi
}
notes_ages() { # library-folder
    local t; t="$(date +%s)"
    touch_at "$((t - 5400))"     "$1/Work/Roadmap.md"
    touch_at "$((t - 9000))"     "$1/Personal/Budget.md"
    touch_at "$((t - 302400))"   "$1/Personal/Taxes.md"
    touch_at "$((t - 1771200))"  "$1/Personal/Japan.md"
    touch_at "$((t - 3801600))"  "$1/Personal/Lisbon.md"
    touch_at "$((t - 69120000))" "$1/Personal/Packing.md"
}
notes_ages "$nl/full"
notes_ages "$nl/sorted"
sorted_settings="$(notes_settings s-sorted "$sorted")"
for theme in light dark; do
    # The face, with a note of the library open (its row selected); a group folded is in the unit test.
    MDEDIT_SETTINGS="$full" shot "notes-pane-$theme" --"$theme" --files --notes "$nl/full/Personal/Budget.md"
    MDEDIT_SETTINGS="$full" shot "notes-closing-$theme" --"$theme" --files --notes --notes-closing \
        --toast-kind warn --toast "The notes library is busy. Try again in a moment." "$nl/full/Personal/Budget.md"
    MDEDIT_SETTINGS="$full" shot "notes-pane-min-$theme" --"$theme" --size 520x360 --files --notes "$nl/full/Personal/Budget.md"
    # The Files face beside it, with the two switches in its head.
    MDEDIT_SETTINGS="$full" shot "notes-switch-files-$theme" --"$theme" --files --folder "$fx" "$fx/showcase.md"
    MDEDIT_SETTINGS="$empty" shot "notes-empty-$theme" --"$theme" --files --notes "$fx/showcase.md"
    MDEDIT_SETTINGS="$nowhere" shot "notes-nofolder-$theme" --"$theme" --files --notes "$fx/showcase.md"
    # Add this file: the tab's menu, the palette, the question, the choice of group; then the
    # page's menu with it, and the palette listing the library's notes by title.
    MDEDIT_SETTINGS="$full" shot "menu-tab-library-$theme" --"$theme" --menu tab "$fx/showcase.md" "$fx/tables.md"
    MDEDIT_SETTINGS="$full" shot "palette-library-$theme" --"$theme" --palette ">notes library" "$fx/showcase.md"
    MDEDIT_SETTINGS="$one" shot "dialog-library-add-$theme" --"$theme" --dialog library-add "$fx/showcase.md"
    MDEDIT_SETTINGS="$full" shot "menu-library-groups-$theme" --"$theme" --menu library "$fx/showcase.md"
    MDEDIT_SETTINGS="$full" shot "menu-page-library-$theme" --"$theme" --menu page "$fx/showcase.md"
    MDEDIT_SETTINGS="$full" shot "palette-notes-$theme" --"$theme" --palette "" "$fx/showcase.md"
    # The sorts, from the head's button, with "Last changed" ticked (library.ini above).
    MDEDIT_SETTINGS="$sorted_settings" shot "menu-notes-sort-$theme" --"$theme" --files --notes --menu notes-sort "$sorted/Personal/Budget.md"
    MDEDIT_SETTINGS="$sorted_settings" shot "menu-notes-sort-contrast-$theme" --"$theme" --files --notes --menu notes-sort --menu-contrast "$sorted/Personal/Budget.md"
    # The pane in the sort the library was left in: the age at a note row's right end, greyed.
    MDEDIT_SETTINGS="$sorted_settings" shot "notes-pane-sorted-changed-$theme" --"$theme" --files --notes "$sorted/Personal/Budget.md"
    # A note held between the pane's rows in the Manual sort: the drop line where it would land,
    # the held row's ghost over the rows, and the pane rows as they stand.
    MDEDIT_SETTINGS="$full" shot "notes-drag-$theme" --"$theme" --files --notes --notes-drag Taxes "$nl/full/Personal/Budget.md"
done
ls "$out" | wc -l
