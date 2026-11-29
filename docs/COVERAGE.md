# Coverage: what GitHub renders and what mdview does

The aim is that anything that renders on GitHub also renders here, and anything we can't render shows its source and a reason.

**See [Not implemented](#not-implemented) for the short list.**

**Status of this list.** It began as my knowledge of GitHub's "Basic writing and formatting syntax", "Working with advanced formatting" and GFM documents. The Phase 1 audit then compared the model with `gh api markdown -f mode=gfm -f context=cli/cli`; the comparisons with GitHub used that API, not github.com itself, so a real repository render may still differ. The parser behaviour below has tests in `crates/core/tests/`. The drawing was checked on 2026-11-12 by rendering `fixtures/everything.md` and small test files with `mdv-bench` on Windows (light theme, 780 px, scale 1.0) and by reading `crates/render`. That is the headless renderer the shell uses, not a look at every row in the app window.

- **Supported:** parsed into the model with a test in `crates/core/tests/`, and drawn by the renderer.
- **Model only:** parsed and kept in the model, but the renderer does not draw it yet. The note says what shows instead.
- **Partly drawn:** drawn, with the limits the note names.
- **Excluded:** the user reviewed and accepted these. We don't implement them.

## Spec suites

Results of `cargo test --release -p mdview-core --test spec`, viewer configuration (all extensions and the autolink pass always on):

| Suite | Examples | Match | Listed exceptions |
|---|---|---|---|
| CommonMark 0.31.2 | 652 | 645 | 7 |
| cmark-gfm `spec.txt` | 672 | 665 | 7 |

**How the comparison works.** The model is rendered to HTML by a test-only writer. Both that and the expected HTML then go through the same reduction (`tests/common/visible.rs`, `normalize.rs`), which keeps only what the allow-list can show. It drops comments and unknown tags, treats `<b>` as `<strong>`, collapses nested strong, removes table sections, ignores URL spelling, whitespace at block starts, empty links and empty paragraphs. Without the reduction, 578 and 598 examples match. The rest are examples with raw HTML, plus nested strong, table sections, the checkbox's `disabled` attribute and the bare-URL exceptions. This comparison answers "does it look the same under our allow-list", not "is the HTML identical". The reduction shares two things with the crate: its entity table and `links::percent_decode`, so a bug in either cancels out on both sides. It also merges synonyms as the crate does (`s`/`strike` to `del`, `ins` to `u`, `var`/`cite`/`dfn` to `em`, `tt`/`samp` to `code`, `section` and similar to `div`) and keeps the children of tags outside the allow-list.

**Exceptions:**

| CommonMark | GFM | Input | Why |
|---|---|---|---|
| 602, 608, 611, 612 | 610, 616, 619, 620 | Plain text URLs and emails | Deliberate. Bare URLs stay linked as on GitHub. |
| 148 | 118 | `<pre>` with a blank line inside a `<table>` HTML block | A blank line ends that HTML block, so `<pre>` closes there. Text and order are kept; the second half is not monospace. A browser would keep it inside `<pre>`. |
| 167 | 137 | `<del>`, blank line, paragraph, `</del>` | Looks the same: the strike goes inside the paragraph instead of around it. |
| 191 | 160 | Indented code directly in a `<tr>` | The model promises that rows hold only cells (see `BlockKind`), so it gets an implied cell. The expected HTML leaves it in the `<tr>`, and a browser would move it before the table. Text and order are kept. |

Numbers 398, 426, 434-436, 473-477 (nested strong), 614 (escape in autolink) and 652 (tagfilter) now match and are not exceptions.

## Basic syntax

| Feature | Status | Notes |
|---|---|---|
| Headings, ATX and setext | Supported | |
| Heading anchors | Supported | Compared with `gh api markdown` on 44 headings in Latin, Turkish, Greek, Arabic, Persian, Indic, Myanmar, Khmer, CJK and emoji, and all agree. Slugs come from the text before whitespace collapses, keep what `\p{Word}` keeps, and use github-slugger's duplicate suffixes. GitHub gives a heading with an empty slug no anchor; here its slug is empty and nothing links to it |
| Bold, italic, bold italic | Supported | |
| Strikethrough `~~x~~`, `~x~` | Supported | The line goes through the middle of the lowercase letters |
| Subscript, superscript with `<sub>`, `<sup>` | Supported | Drawn smaller and shifted below or above the baseline |
| Underline with `<ins>`, `<u>` | Supported | |
| Blockquotes | Supported | |
| Inline code, fenced and indented code | Supported | A fenced block shows its language at the top right. Long lines wrap inside the box. A block whose first line would run under that label wraps short of it instead |
| Syntax highlighting | Partly drawn | In-process with syntect's bundled syntaxes and themes (`crates/render/src/highlight.rs`): InspiredGitHub in light, base16-ocean.dark in dark. The language is looked up by name, then by file extension. TypeScript, TSX and JSX are read as JavaScript, and TOML has a small scanner of its own, since the bundled set has neither. Kotlin (`kotlin`, `kt`, `kts`), Swift, PowerShell (`powershell`, `pwsh`, `ps1`, `psm1`, `psd1`) Dockerfile (`dockerfile`, `docker`, `containerfile`), and Vue and Svelte single-file components (`vue`, `svelte`: markup, `<script>` as TypeScript, `<style>` as CSS, SCSS or Less, and the template expressions and directives) have line scanners in the shared `mdshared-highlight`, coloured from the same two themes. `lang="sass"`, `stylus` and `pug` blocks inside a component are read as CSS or HTML. A language with no syntax stays plain monospace. Blocks over 256 KiB stay plain |
| Links, reference links, relative links | Supported | Following them per the old app's rules. A link or image naming a host through `//host/x`, `\\host\x` or any mix of the two is ignored even in percent-encoded form, because on Windows it would contact that host |
| Section links, `#fragment` | Supported | Also accepts `user-content-` and percent-encoding, decoded once in `Document::resolve_fragment` |
| Images, local | Supported | PNG, JPEG, GIF and WebP decode in-process, the format taken from the file's bytes, not its extension; SVG draws through `mdview-engine` (resvg). Animated GIF and WebP play in a window, with the file's frame delays (10 ms or less plays as 100 ms), disposal methods and loop count, only while on screen; they stay on their first frame in a `--shot` render, when "Play animated images" is off in Settings, when Windows' "Animation effects" setting is off, and when the file has more than 10,000 frames or a canvas over 4 M pixels. A file over 12 MiB or 24 M pixels, an unreadable one or another format keeps its alt text as `[image: alt]` |
| Images, remote | Supported | Fetched over WinHTTP by the shared `mdshared-fetch` (GET only, no cookies or credentials, at most 5 redirects, never https to http), with a disk cache. Off until the reader allows them: a bar above the page counts the document's remote images and offers to load them for that document, and the "Always load remote images" setting loads them everywhere. An image at an address on this PC or the local network is refused (toolkit R3) unless "Load images from this PC or local network" is on; it adds to the document's own permission. A held-back image with a declared `width` and `height` keeps a grey box of that size; one without keeps its alt text |
| `<picture>` with light and dark sources | Supported | The source for the current theme is drawn. A `<source>` counts only as a direct child of a `<picture>`, only for its first `<img>`, and only while that picture's block is open; the first matching source wins. A picture that closes without an image leaves nothing behind |
| Ordered, unordered, nested lists | Supported | |
| Task lists | Supported | A click on a box flips it in the file, after asking once per file (or never, with the menu setting); the write is the one mark between the brackets |
| Backslash escapes, entities | Supported | |
| Hard and soft line breaks | Supported | |
| Hidden comments `<!-- -->` | Supported | |
| Footnotes | Supported | Numbering follows first reference, including one inside a duplicate definition, and the first definition of a label wins. References draw as small `[n]` links. The renderer draws one list after the last block, under a rule, in order of first reference, and draws no definition in flow, wherever it was written. An unreferenced definition (number 0) is not drawn. Find skips a definition that is not listed. The model still keeps each definition where it was written: see the known gaps |
| Alerts: note, tip, important, warning, caution | Supported | Each kind has its own title, bar and tint colour, in both themes. Compared with `gh api markdown` (context `cli/cli`). Title text on the marker line, an empty alert, and one inside a quote, list item, footnote, `<div>` or `<details>` stay plain quotes showing the literal marker. A blank quote line between the marker and a heading, rule or `***` makes it an ordinary child, so the alert stays. `-` and `--` under the marker make that line a setext heading, as on GitHub. A `<td>` or `<th>` resets the `<div>`, list and quote ancestors, so an alert inside a cell is kept unless `<details>` is above it. Empty inline HTML (`<i></i>`, `<a href=x></a>`, `<img>`, `<p></p>`, `<span></span>`) counts as content, while a comment, `<foo>`, `<a>` with no href or a raw `<input>` does not |
| Tables, alignment, inline content | Supported | A table is as wide as its content, as on GitHub: each column between its longest word and its longest line. One wider than the page takes the page's width and its columns give up room in proportion to what they can spare. When even the longest words do not fit side by side, the widest columns are cut to one width and their words break inside the cells; there is no sideways scrolling, where GitHub scrolls the table |
| Horizontal rules | Supported | |
| Bare URL and email autolinks | Supported | Including `_`, `*`, `~` inside a URL |
| Wiki-links `[[Note]]`, `[[Note\|text]]`, `[[Note#Heading]]`, `[[#Heading]]`, `[[folder/Note]]` | Supported | Not GitHub syntax (Obsidian's), and second to CommonMark: the pass (`find_wiki` in `parse.rs`) runs only on what the Markdown parser left as plain text, so `[[1]](url)`, `[[2]][ref]`, `[[x]][]` and `[[x]]` with a definition for `x` are the links they always were, and code is untouched; the spec suites run unchanged. **A `[[name]]` is a link only when its note is found, or when a folder is open.** With no folder open, a name that is not a file beside the document stays as written, brackets included (`[[nodiscard]]`). `[[#Heading]]` and `[[#^block]]` need only the open document, so they are links with no folder open too, and one whose heading or block is not on the page is drawn as a missing link. `[[Note#^block]]` opens the note at the block that carries the Obsidian id `^block` (a paragraph, a list item's text or a heading ending in ` ^id`, or the block before an id on a line of its own); an id that is not found leaves the note at its top. With a folder open, a note that is not there draws muted with a dashed underline and a click says so; nothing is created. Opening or closing a folder, or a note appearing, turns brackets into links and back without a reload message. A link with no text shows the note's name, `Note > Heading` or the heading. In a table the bar is written `\|`. The text after the bar may hold emphasis, strong text and code (`[[Note\|a *b* c]]` is one link) when its `]]` closes on the same line; a label that never closes, or one that starts with a web address, stays as written. A bare name is looked for in the linking file's folder, then anywhere under the open folder (nearest the root, then `.md` before `.markdown`, then path order); a path from the open folder, then from the file's folder, then as the end of any note's path; names compare without case. A target with a bracket, an escaped bracket, and a web address stay as written |
| Wiki embeds `![[...]]` | Partly drawn | `![[picture.png]]` (`png`, `jpg`, `jpeg`, `gif`, `webp`, `svg`, no `#heading`) shows the picture when the file is beside the document, as `![](picture.png)` does; a size after a bar (`\|200`) is ignored and nothing is transcluded. Any other name is a link to the note when it is found (as `[[Note]]`), else it stays as written. An embed is never drawn as a missing link, and a picture that is found only elsewhere in the open folder is not shown |

## Advanced formatting

| Feature | Status | Notes |
|---|---|---|
| Collapsed sections, `<details>` and `<summary>` | Supported | A chevron before the summary; clicking it opens or closes the block. Open state is view state in the renderer, starting from the `open` attribute. Find skips the body of a closed one |
| Math: `$..$`, `$$..$$`, ```` ```math ```` | Supported | TeX through RaTeX in `mdview-engine`. Inline math sits on the text baseline; display math is centred. Over 4 KiB, or TeX that does not parse, shows its source: inline as code-styled text, a block in a code box labelled `math`. A block's label then says why. Right-click a formula for "Copy formula source". What may touch the delimiters follows GitHub, as measured below |
| GitHub's `` $`..`$ `` math form | Supported | Rewritten to `$..$` before parsing, outside fenced code, one line, formula without `$` or a backtick (`github_math` in `parse.rs`) |
| Mermaid | Supported for 31 of merman's 34 families | Through merman in `mdview-engine`, centred and shrunk to fit the column. Over 64 KiB, a family that is not enabled, or a diagram merman rejects shows its source in a code box labelled `mermaid`; the label then says why (over the limit, not a supported kind, or could not be drawn). Right-click a diagram for "Copy diagram source". Per-family table below |
| Front matter as a table | Supported | `crates/core/src/frontmatter.rs`: a leading `---` block whose first line is `key:` becomes a Property/Value table of its top-level `key: value` pairs; nested or list values show the block as a `yaml` code block; anything else stays a rule |
| Emoji shortcodes `:+1:` | Supported | `crates/core/src/emoji.rs`: all 1913 GitHub (gemoji) shortcodes, generated into `emoji_table.rs` by `crates/core/tools/gen_emoji.py` and looked up by binary search; replaced in running text only, case-sensitive, unknown names and GitHub's image-only ones (`:octocat:`, `:shipit:`) stay as typed. Drawn with the system colour emoji font |
| `<kbd>`, `<code>`, `<tt>`, `<samp>`, `<var>`, `<cite>`, `<dfn>` | Supported | `<kbd>` draws like inline code (monospace on a tinted box), without GitHub's key border |
| `<mark>` | Supported | A yellow highlight behind the text, GitHub's attention colour in each theme |
| `<p>`, `<div>`, `<center>`, HTML tables and lists | Supported | Inside a table cell or a paragraph as well: see the known gaps for the differences |
| `align` on paragraphs, headings, `<div>`, `<center>`, figures and cells | Supported | `left`, `center`, `right` and `justify`; a `<div align>` or `<center>` aligns the Markdown inside it. `justify` stretches every line but the last |
| `align` on `<hr>` | Supported | With `width`, places the rule at the left (the default, as on GitHub, whose CSS overrides the browser's centring), centre or right |
| `align` on `<table>` and `<tr>` | Supported | A row's `align` is the alignment of its cells that state none. A table's `align` (`center`, `right`) places a table narrower than the column, and a table that states none takes the `align` of a `<div>`, `<center>` or `<figure>` around it |
| `align` on `<img>` | Supported | `middle` centres the image on the lowercase letters of its line and `top` hangs it from the top of the text. `left` and `right` float the image at that side, as a browser does: the lines beside it are shorter, and the blocks after its paragraph go on beside it until its bottom is passed, then run the full width. Paragraphs, headings and list items wrap line by line (beside a float at the left a list item moves over with its marker); code blocks, quotes, alerts and `<details>` stand beside it as a narrower box and keep that width; a rule spans what the float leaves; diagrams and display math start below it, and so does a table unless its natural width fits the room the floats leave (then it stands beside them, aligned in that room, and is never narrowed); `<br clear="left|right|all|both">` ends the block and starts the next below the floats at that side. Every floated image of a paragraph floats; one that starts while another on its side is open goes below that one, and beside one on the other side. A list item, quote, `<details>` or figure grows to hold a float that starts in it, and so does the end of the page; a `<div>` lets it run on. An image too wide to leave 120 px of text stays in the line. `fixtures/floats.md` |
| `dir` on HTML blocks | Supported | `rtl` and `ltr` on a block, or on a block around it, are the base direction of the paragraphs, list text and headings inside: the side they start from and the order of punctuation and mixed-direction runs. Without a `dir`, and with `auto`, each paragraph takes its direction from its own first strong character, as GitHub's `dir="auto"` does. Table cells do not take a `dir` |
| `width` on `<hr>` | Supported | Pixels or a percentage of the column |
| `width`, `height`, `valign` on tables, rows, cells | Supported | A table's `width` (px or %) is its width, up to the column's and never under its longest words; room its content does not need goes to the columns that state no width, in proportion to their longest lines. A cell's `width` in px is its column's width, padding included, and takes the place of its longest line (never under its longest word); in % it is that share of the table, and a table with no `width` grows, up to the column, until the share holds. Stated columns are served before the others when the table is too wide. On a cell with `colspan`, a px `width` is what the cell asks of its columns and a % is ignored. A `height` in px on a row or cell is the least height of that row; a percentage is ignored. `valign` on a cell, or on its row, is `top` (the default here, where a browser's is `middle`), `middle` or `bottom`; `baseline` draws as `top`. A length follows the HTML rule: digits, an optional fraction, and `%` only when it comes immediately, so `10em` is 10 while `+5` and `.5` are no length. Pixels stop at 12000 |
| `type` on `<ol>`, `<ul>` and `<li>` | Supported | `a`, `A`, `i`, `I`, `1` on ordered lists and items; `disc`, `circle`, `square` on unordered ones |
| `colspan`, `rowspan` | Supported | Clamped to 1-1000 and 1-65534 as a browser does, except that `rowspan="0"` means 1 and not the rest of the section. A leading `+` is accepted |
| `<img>` with width and height | Supported | Clamped to 2000 on both axes together, keeping the ratio, as GitHub does. With one of the two, the other follows the image's ratio. A width wider than the column shrinks to it. A percentage width is of the column; a percentage height is ignored |
| `<img>` with no usable `src` | Supported | Keeps its alt text, as on GitHub |
| Raw `<input>` outside a task list | Supported | Ignored, as GitHub's sanitizer removes it; a Markdown task box still draws |
| `<dl>`, `<dt>`, `<dd>` | Supported | `<dt>` is a `DefTerm` block drawn bold; `<dd>` a `DefDesc` block indented 16 px with 16 px between groups; either end tag may be omitted. Inline and block Markdown inside both works |
| `<figure>`, `<figcaption>` | Supported | `Figure { align }` holds its content left-aligned as on GitHub, or centred with `align="center"`; the caption is a `FigCaption` block in muted text at 0.9 size. A figure has GitHub's 40 px side margin, less in a column narrower than 160 px |
| `<section>`, `<article>`, `<aside>`, `<header>`, `<footer>`, `<main>`, `<nav>`, `<address>` | Supported as plain blocks | |
| `<caption>` | Supported | Text above the table's grid, centred on the table. One wider than its table stays on one line while the column has room, where a browser wraps it at the table's width. In the model it is a `FigCaption` block inside an implied row and cell, which the table picks out |
| `<small>`, `<q>` | Supported | `<small>` draws at the small size; `<q>` between curly quotes (`SpanKind::Small`/`Quote`) |
| `<ruby>` with `<rt>`/`<rp>` | Partly drawn | `SpanKind::Ruby` and `RubyNote`. Each annotation is drawn at half size, centred above its base, in a band the line is made taller by; `<rp>` text is dropped. The annotation text stays in the document text, so find, selection and copy read `base+annotation`-style (base then annotation). Limits: an annotation wider than its base overhangs its neighbours instead of pushing them apart, a base is not broken across lines (up to 40 characters; a longer one may wrap, and its annotation is then over the first line), half-size text is small to read, and a ruby that starts mid-word may let a line break between the two halves |
| `<abbr>`, `<bdo>`, `<time>` and similar | Partly drawn | `<abbr title>` is underlined with dots and shows its title in the hover card (an `<abbr>` with no title is plain text); `<time>` is plain text; `<bdo>` keeps its text with no direction override |
| Inline CSS `style=` | Excluded | GitHub strips it too |
| `hspace` on images; `cellpadding`, `cellspacing` on tables; `nowrap` on cells | Excluded | GitHub keeps these and the model drops them. Spacing only. Worth adding if real documents show them |
| `<li value>` | Excluded | GitHub keeps it; numbering here ignores it |
| `align`, `valign` on `<thead>`, `<tbody>`, `<tfoot>`; `dir` on `<span>` | Excluded | GitHub keeps these, but those tags leave no node in the model to hold them. Text is kept. `<tr>` and cells do carry them |
| Script, style, iframe | Never run | Shown as literal text, as GitHub's tag filter does: `<style>.a {}</style>` reads as itself. Nothing here executes or loads either way |
| `object`, `embed`, `head`, `template` | Supported | The tag is dropped and its children are kept, as on GitHub, so an `<object>` fallback and its link still show |

## Things that only make sense on GitHub

| Feature | Status | Reason |
|---|---|---|
| `@mentions`, `#123` issue refs, commit SHAs, custom autolink references | Excluded | They need a repository and network context. They read as plain text |
| Issue and PR task-list state, sub-issue lists | Excluded | Read-only viewer with no server |
| Code permalinks rendered as snippets | Excluded | Needs network and repository access. Stays a link |
| Attached video and asset URLs as players | Excluded | No media engine, which would hurt launch and memory. Stays a link |
| Colour chips for `#ffffff` in code | Excluded | GitHub shows these only in issues and PRs |
| GeoJSON and TopoJSON maps | Excluded | Needs map tiles from the network. Shown as a code block |
| ASCII STL 3D models | Excluded | Needs a 3D renderer. Shown as a code block |

## Mermaid families

merman 0.9.3 has 34 diagram families as cargo features. The toolkit's `mdshared-md-engine` enables
every one that renders cleanly without ELK (EPL-2.0) or the Cytoscape layout;
`cargo tree -p mdshared-md-engine` shows neither crate. "Cleanly" means: every label visible and inside its shape, no overlapping or clipped text,
readable in both themes, no panic, well under 300 ms. Samples of the 23 added families are in
`fixtures/diagrams-more.md`; the render test now lives in the toolkit's `mdshared-md-engine`. Times are the
renderer's whole layout pass for a page holding one diagram (engine process already warm), light
theme, on this Windows host.

| Family | Status | Time | Notes |
|---|---|---|---|
| flowchart, sequence, class, state, ER, gantt, pie, mindmap | Enabled | | The original eight; their output is unchanged |
| timeline | Enabled | 69 ms | Fixed-grid layout, so it takes 16 px text; labels forced dark on the pastel light-theme boxes |
| journey | Enabled | 62 ms | 20 px text (150-unit boxes are scaled to the page); fallback labels inlined at their `<use>` offset; dark title recoloured |
| gitGraph | Enabled | 36 ms | Dark commit labels are dim grey on dark, readable but low contrast (borderline) |
| C4 (context, container, component, dynamic, deployment) | Enabled | 63 ms | Dark relationship lines and labels recoloured; the title and the element descriptions are small |
| sankey | Enabled | 58 ms | |
| xychart | Enabled | 47 ms | Light-theme bars are very pale (default palette) |
| quadrantChart | Enabled | 42 ms | Dark point colour set so dots show |
| requirement | Enabled | 46 ms | |
| block | Enabled | 32 ms | Small at its natural size |
| packet | Enabled | 40 ms | Small text at its natural size; dark byte numbers and title recoloured |
| kanban | Enabled | 38 ms | Needed the multi-line label fix (a wrapped card lost its second line) |
| radar | Enabled | 68 ms | Dark graticule rings and axis lines recoloured to a dim grey; the title is small |
| treemap | Enabled | 62 ms | Section captions are small; white leaf text on a pale fill in light theme (borderline) |
| ishikawa | Enabled | 41 ms | |
| treeView | Enabled | 29 ms | No font named, so it takes the sans stack; dark label and line colours set |
| venn | Enabled | 50 ms | |
| useCase | Enabled | 35 ms | Label groups lose merman's left shift (`centre_label_groups`), so each label is centred in its ellipse |
| zenuml | Enabled | 34 ms | Its fixed light stylesheet is recoloured for dark theme (dark card, light text and lines); participant labels drawn at 14 px to fit boxes measured for a narrower font |
| cynefin | Enabled | 81 ms | The dashed boundary crosses the "Confusion" caption (borderline) |
| eventModeling | Enabled | 41 ms | Dark lane titles recoloured |
| agentFlow | Enabled | 31 ms | |
| swimlane | Enabled | 33 ms | |
| railroad (all four dialects) | Enabled | 47 ms | The IR dialect needs exact `terminal(...)` syntax; a malformed one falls back to source |
| architecture | **Excluded** | | Needs the Cytoscape layout (`layout-cytoscape`); without it merman fails, so an `architecture-beta` block keeps its source in a code box labelled `mermaid` |
| wardley | **Excluded** | | Text about 5 px tall at its natural size and the "Business" anchor label stays black on the dark page |
| info | **Excluded** | | Only prints the merman version; no value in a document |
| flowchart and class `elk` layouts | **Excluded** | | ELK is EPL-2.0 (`layout-elk` is off) |

## Not implemented

**Accepted exclusions** (rows marked Excluded above):

- GitHub-only features: `@mentions`, issue refs, commit SHAs, custom autolinks, issue and PR task state, code permalink snippets, video and asset players, colour chips, GeoJSON and TopoJSON maps, ASCII STL models.
- Inline CSS `style=`, `hspace`, `cellpadding`, `cellspacing`, `nowrap`, `<li value>`, `align` and `valign` on table sections, `dir` on `<span>`.

**Drawn with limits** (rows marked Partly drawn above, and notes elsewhere):

- Syntax highlighting covers syntect's bundled languages, TypeScript and JSX read as JavaScript, TOML, and scanners for Kotlin, Swift, PowerShell and Dockerfile (interpolation bodies stay plain); other languages stay plain.
- Beside a floated image: a diagram or display math starts below it instead of narrowing (a table stands beside it when it fits); a code block, quote or `<details>` that is taller than the float keeps its narrower width to its end; an image floated inside a heading or a table cell stays in its line; `<br clear>` splits the block it is in (the paragraph gap shows between the parts) and clears nothing in a heading or a tight list item's own text; text with `dir="rtl"` beside a float has not been looked at.
- `<ruby>` annotations are half size; a base is kept on one line up to 40 characters.
- An animated GIF or WebP over 10,000 frames or 4 M pixels shows its first frame only. A window that is covered by another (not minimised) stops animating within about a second on Windows (asked of GDI; never tried with a real covered window) and where the system reports occlusion (X11, macOS); on Wayland it goes on animating.
- An `architecture-beta` Mermaid block keeps its source. Packet and C4 diagram text is small at its natural size.
- `<bdo>` keeps its text without a direction override.

**Known defects:** the fixes from [AUDIT_PHASE1.md](AUDIT_PHASE1.md) are on `main`. What remains differs from GitHub in the known gaps below, and each gap says what GitHub does.

## Known gaps in what is claimed as supported

- Find does no Unicode normalization: a decomposed `é` does not match a composed one. The old app didn't either.
- Bare URL delimiter handling is skipped for a document that already contains a character from U+E000 to U+E03F, so such a document can truncate those URLs at `_`, `*` or `~`, and a rejected alert's marker shows as its own paragraph rather than joined to the text after it. The document's own characters are left alone either way.
- A block tag inside a Markdown heading (`# a <div>b</div>`) is ignored with its text kept, so the heading stays one outline entry. GitHub keeps the tag inside the heading.
- A block tag in a paragraph splits it as a browser does, and in a table cell it opens child blocks. Markdown formatting open at that point carries into the new blocks, but text after its end closes the anonymous block it was in, so `**a <p>b</p> c** d` puts `d` on a new line. A browser keeps it on the line of `c`.
- A `<pre>` opened inline loses Markdown formatting inside it, which GitHub would apply: the model's code blocks hold plain text.
- A `<video>` keeps its fallback text, where GitHub drops it. Script, style and iframe now show as literal text, and `object`, `embed`, `head` and `template` keep their children, both as GitHub does.
- Content where a table or list has no room for it stays in document order, so its text and order are kept but its place is not GitHub's. Stray text or inline HTML in a `<table>` or `<tr>` gets an implied cell, where GitHub moves it before the table; a stray `<br>` or `<img>` there keeps a cell of its own with the break or picture, and a link wrapped around a `<td>` stays on the cell's text. Stray content in a `<ul>` or `<ol>` gets an item with no marker (`ListMarker::None`), where GitHub leaves it bare in the list. A lone `<td>` or `<tr>` drops the tag and keeps the text as on GitHub; a lone `<li>` gets a list around it, which is the model's choice and GitHub does not wrap it.
- GitHub autolinks the raw source, so inside a bare URL it doesn't decode an entity: `http://a.b/c&amp;d` shows `&amp;` literally and links to that, and `http://a.b/c&#35;` ends the link before the `;`. Here the entity is decoded and stays in the link. A URL ending in a letter-only named entity does trim as on GitHub; `&nbsp;` and `&lt;` end a link here where GitHub keeps going, and a digit-bearing name such as `&frac12;` does not trim because GitHub's rule stops at anything but letters.
- Alerts still differ from GitHub in these cases. A marker that is not on the quote's first line, as in `> ` (blank) or `> <!-- c -->` followed by `> [!NOTE]`, stays a plain quote here and is an alert there. An alert marker that is also a reference label (`[!NOTE]: /u`) stays an alert here and becomes a plain quote with a link there. A footnote definition directly under a marker rejects the alert on both, but the definition's text stays in the model here (GitHub draws no unreferenced definition).
- Footnote definitions are drawn as GitHub does: one list at the end in order of first reference, out of any quote, with unreferenced ones hidden. The model does not move them, though: each stays where it was written, in source order and inside its container, and an unreferenced one keeps its text with number 0. Find skips a definition the list does not show (unreferenced, or a second definition of a label), but it orders matches in a mid-file definition by where the definition was written rather than where the list draws it.
- Find hides the source of a math or diagram block the engine draws over, and searches the source of one that is shown instead: an oversize block, a Mermaid family the engine is built without (`architecture`, `wardley`, `info`), and a block the engine rejected. The last kind is known only once the block has been laid out, so a search made in the first second after a large file opens can miss it; the shell searches again as the page is measured.
- Block containers nested over 256 deep add no block, so their content joins the deepest one with its text kept. Tables and lists at that depth lose their structure, keeping cell and item text as separate lines. The real bound is five levels past that for an implied row, its cell and a leaf inside. GitHub keeps going.
- Find stops at 64 character comparisons per byte of text and marks its count with `+`. A query up to 64 characters can't reach this, and a longer one reaches it when enough of the file nearly matches it: a 300-character query on a file about a quarter made of a run of its first character misses a real hit and reports `capped`. The flag is set, so the result is incomplete rather than silently wrong; the shell must show it that way. A query containing a line break matches wrapped text (a CRLF pair counts as one break), but a selection from inside a code block or across two paragraphs still never matches.
- HTML nested over 512 elements deep ignores the deeper tags and keeps their text. Repeats of one inline tag left open across blocks count once, so `<i><i>` needs one `</i>`. Past one re-opened span per 4 bytes of input, unclosed tags stop carrying over and the document shows a warning.
- Math delimiters use a rule measured with `gh api markdown` (context `cli/cli`), since GitHub doesn't document it. A span opens after whitespace, `(`, a closing code span, a closing tag, `<br>`, or the start of `**` or `~~` at a boundary. It doesn't open after a letter or digit in any script, other punctuation, a non-breaking or ideographic space, `*`, `_`, a link's `[` or an opening tag. It can't end right before an ASCII letter, digit, `_`, or a single `*`. A different `gh api` context or a later change on GitHub's side could move this. Known differences: `_a_$x$`-style spans after a closing `_` or `*` follow GitHub only when a letter or digit is right before that delimiter, and once one pair in a block is rejected, that block's remaining `$` are decided from the source text, not from parser events, so a `$` inside a link destination or raw HTML tag counts as a delimiter there. In that same fallback, a span right after `>` on a continuation line of a block quote counts as not at a boundary. A document containing U+E003 can't use the re-parse, so bad spans show literally and Markdown inside them is lost.
- `xmpp:` and `mailto:` forms are linked as in the GFM spec; I did not confirm that github.com still does this.

## Known limits

- Hostile input has a large memory peak, even inside the 16 MiB limit. The worst case found is 16 MiB of `#\n`: about 1.85 GiB peak RSS, about 540 MiB retained, 8.4 M blocks, in about 2.7 s on the audit machine (Linux, measured with a probe outside this repo). 16 MiB of `>` peaks at about 1.1 GiB with the block depth limit in place (about 1.6 GiB without it) and retains nothing; 16 MiB of `[` peaks at about 1.05 GiB. Pulldown-cmark builds its tree before the first event, so most of the `>` peak is not this crate's; for `#\n` it is, because about four fifths of that peak is this crate's own blocks and anchors. Retained memory therefore grows with block count, not only with nesting: `- a\n` retains about 35 MiB at 2 MiB of input. Lowering the file limit is the one certain lever, and real documents stay far below it.
- The 16 MiB limit is on the bytes on disk. A UTF-16 or invalid UTF-8 file can decode to as much as 48 MiB of text, and that text is what gets parsed.
