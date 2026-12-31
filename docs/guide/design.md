# design: a finished picture from a JSON spec

`photal-cli design --spec poster.json --out poster.png` lays out text, pictures, shapes and flex groups, draws them as live layers, checks the result and writes it. Use it for posters, covers, thumbnails, social posts, cards, slides and store shots, in Arabic and English.

```
photal-cli design --spec poster.json --out poster.png --save poster.psd --preview small.png --check
```

| Option | Does |
|---|---|
| `--spec FILE` | The design. Relative paths inside it start at its own folder |
| `--template NAME` | Start from a ready design instead of a spec, see «The library» |
| `--out FILE` | PNG, JPEG, WebP, SVG, TIFF or PDF, by extension |
| `--save FILE` | `.psd` or `.pcraft`: every element is a named layer; text stays text, shapes stay shapes, pictures are smart objects |
| `--preview FILE` | A small copy (long side 800) to look at |
| `--check` | Exit 1 when an issue is found. The files are still written |
| `--only NAME` | Only this variant; `main` is the design itself. Repeatable |
| `--list sizes`, `shapes`, `fonts`, `templates`, `textures` | What a spec can name. `fonts` says which families have Arabic; with `--out`, the last two draw a sheet to look at |
| `--find-icon WORDS` | Icons by an English or Arabic word, drawn with `--out` |

`--check` alone, without a file to write, only lays out and checks.

**Work like this:** write the spec, run with `--preview --check`, fix the issues, then open the preview. The checker catches unreadable and misplaced text; it does not judge whether the design is good.

## Output

One JSON line: `{"ok", "issues": n, "designs": [{"name", "size", "files", "elements", "issues"}]}`. Each element has `name`, `type` and `box` `[x, y, w, h]`; text also has `size`, `lines` and `ink` (where its pixels are). A wrong spec writes nothing, exits 1 and lists every mistake with its JSON path and the allowed values.

| Issue | Means |
|---|---|
| `overflow` | The text does not fit its box, even at the smallest `fit` size |
| `canvas` | The canvas cuts the text |
| `margin` | The text enters the safe margin |
| `contrast` | Under 4.5:1 (3:1 for large text), measured on the final pixels around the letters |
| `overlap` | Something is drawn over the text, or its own lines touch |
| `small` | Under the readable size for this canvas (`minText`) |
| `upscale` | A picture is enlarged beyond its pixels |
| `font`, `glyph` | A family or a letter is missing; the message names the substitute |

An issue you intend: `"allow": ["overlap"]` on the element.

## Top level

| Key | Value |
|---|---|
| `size` | A preset or `[w, h]` in pixels. Presets: `youtube-thumbnail`, `youtube-banner`, `story`, `post`, `portrait`, `landscape`, `slide`, `og`, `x-post`, `cover`, `a4`, `a4-landscape`, `a3`, `card`, `app-icon`, `app-store-iphone`, `app-store-ipad`, `play-store-phone`, `play-feature` |
| `dpi` | Default 72, or 300 for the paper presets |
| `direction` | `ltr` (default) or `rtl`: where `start` is, and which way rows run |
| `margin` | The safe area: one length, `[vertical, horizontal]` or `[top, right, bottom, left]`. Default 5% of the short side |
| `minText` | The smallest readable text, in pixels, instead of the preset's |
| `theme` | `font`, `colors` (name to colour) and `text` (name to text keys, used by `"style": "name"`). `colors.text` is the default text colour |
| `light` | Where the light of every `finish` comes from: `top` (default), `top-left`, `top-right` |
| `background` | A colour, a gradient, or `{"image", "focus", "blur", "color", "scrim"}`. `scrim` is a colour or gradient over the picture; `"darken": 40` is a plain black one |
| `elements` | Drawn in order, the last on top |
| `variants` | Other sizes of the same design, see below |

**Lengths:** `120` (pixels), `"8%"`, `"24pt"`, `"10mm"`. Percent is of the parent for `box`, `width` and `height`, of the canvas for `offset`, of the element's short side for `radius`, and of the canvas's short side elsewhere.

**Colours:** `"#rgb"`, `"#rrggbb"`, `"#rrggbbaa"`, `white`, `black`, `transparent`, `"$name"` from the theme, `"$name/60"` for 60% opacity.

**Gradients** go wherever a fill does: `{"linear": ["#a00", "#00a"], "angle": 180}` (CSS angles: 180 runs down, 90 to the right) or `{"radial": [...], "center": [50, 40], "scale": 100}`. Stops are spread evenly, or placed: `[[0, "#000000"], [60, "#00000000"]]`.

## Every element

| Key | Value |
|---|---|
| `type` | `text`, `image`, `icon`, `shape`, `group` |
| `name` | The layer's name, and how variants find it. Name what matters |
| `at`, `offset` | `top-left`, `top`, `top-right`, `left`, `center`, `right`, `bottom-left`, `bottom`, `bottom-right`, inside the margin; `offset` `[x, y]` moves it. `"bleed": true` measures from the canvas edge instead |
| `box` | `[x, y, w, h]`, instead of `at` |
| `width`, `height` | A length, or `"fill"`. Left out, the element hugs its content |
| `grow` | In a group: its share of the space left |
| `opacity`, `blend`, `rotate` | 0 to 100; `multiply`, `screen`, `overlay`, `soft-light`...; degrees |
| `shadow` | `soft`, `medium`, `strong`, or `{"x", "y", "blur", "spread", "color", "opacity"}` |
| `stroke` | `{"width", "color", "position", "ends"}`: `inside`, `center`, `outside` (default outside for text, center for a `path`, inside for the rest); `ends` `round` or `square` |
| `finish` | A material: `satin`, `card`, `tile`, `glass`, `inset`, `gold`, `silver`, `copper`, `neon`, or `{"name", "depth"}` (percent). On a group it needs a `fill`. When to use which: `guide icons` |
| `rim`, `bevel`, `innerShadow`, `innerGlow`, `glow` | The single parts of a finish: `rim` a colour or `{"color", "width"}`; `bevel` `true` or `{"size", "depth", "soften", "highlight", "shade"}`; the shadow as `shadow`; the glows `true` or `{"blur", "spread", "color", "opacity"}` |
| `clipped` | `true`: seen only inside the element right under it |
| `direction`, `allow` | As above, for this element |

Inside a group the group places its children; a child with `at` or `box` leaves the flow and is placed in the group's box.

### text

`text` is a string, or a list of strings and runs: `["Edit ", {"text": "faster", "color": "$hot"}]`. A run takes `font`, `weight`, `italic`, `color`, `scale` (percent), `tracking`, `underline`, `strike`, `highlight`. `\n` breaks a line. Digits stay as written.

| Key | Value |
|---|---|
| `style` | A name from `theme.text`; the element's own keys win |
| `font` | A family, or a list where each letter takes the first family that has it: `["Poppins", "Cairo"]` |
| `weight` | 100 to 1000 or a name (`bold`) |
| `size` or `fit` | Pixels; or `[min, max]`: the largest that fits the width, `maxLines` and height |
| `maxLines`, `wrap` | `wrap`: `balance` (default, even lines), `greedy`, `none` |
| `lineHeight` | Default 1.2, Arabic 1.4. Arabic with vowel marks needs 1.5 or more in a big title |
| `tracking` | Thousandths of an em; never applied to Arabic |
| `align`, `valign` | `start`, `center`, `end`, `left`, `right`; `top`, `center`, `bottom` in a taller box |
| `color` | A colour or gradient (a text gradient is opaque and has no `center`) |
| `highlight` | A colour, or `{"color", "padding", "radius"}`: a marker box behind the words |
| `glow` | `true` or `{"blur", "spread", "color", "opacity"}` |

A text's box runs from the top of its letters to the baseline (plus half a tail for Arabic), so gaps are optical. Vowel marks and tails hang outside it: leave a bigger `gap` under a large Arabic title.

### image, icon

`src` is a picture or SVG. An image covers its box: `"fit": "contain"` shows it whole, `focus` (`"top"` or `[x%, y%]`) says what stays in view. Also `radius` (a length, `"full"`, or four corners), `mask` (any shape name), `blur`, `tint` (one flat colour), `overlay` (a colour or gradient on top). `size` sets both sides. An icon is contained, and its `color` recolours it.

### shape

`shape`: `rect` (default), `ellipse`, `circle`, `line` (`thickness`), `triangle`, `polygon` (`sides`), `star` (`sides`, `ratio`), or a preset such as `Heart`, `Arrow Right`, `Speech Bubble` (`--list shapes`). `fill`, `radius`, `blur`.

Or `path` instead of `shape`: any outline as SVG path data, in the pixels of the canvas, with holes. It stays where its numbers put it; with a `box`, or `width` and `height`, it is stretched into that place. An open path with a `stroke` is a line.

### group

A flex stack: `layout` `column` (default) or `row`, `gap`, `padding`, `align` across (`start`, `center`, `end`, `stretch`, `baseline`; default `start` in a column, `center` in a row), `justify` along (`start`, `center`, `end`, `between`, `around`, `evenly`). With `fill`, `radius`, `stroke` and `shadow` it is a card or button; `"clip": true` cuts its children to its box. Groups nest.

## Variants

`{"name": "story", "size": "story", "elements": {"title": {"maxLines": 3}, "lead": null}}` changes any top-level key; `elements` changes elements by their `name`, at any depth, and `null` removes one. The files are `poster-story.png`, `poster-story.psd`.

## The library

**Templates** are whole designs with named slots, each in English and Arabic: posters, announcements, social posts, stories, quotes, covers, thumbnails, cards, certificates, invitations, price lists, slides, charts, reports, CVs, timetables, worksheets, sales, before and after.

```
photal-cli design --list templates --out sheet.png
photal-cli design --template event-poster --lang ar --set title="أمسية شعرية" --set date="الخميس ٨ مساءً" --out poster.png --check
```

`--list templates` names each one's slots. A slot left out keeps its example, so set all that show; an empty value (`--set button=`) takes its part out. Rows: `--set items="Tea|8; Coffee|12"`. `--set accent=#c2410c` changes the colour. `--spec-out filled.json` writes the ordinary spec, to go on from there.

**Icons** come by name, no file needed: `{"type": "icon", "src": "phosphor:envelope-duotone", "size": 64, "color": "$accent"}`. Phosphor has `thin`, `light`, `regular` (unsaid), `bold`, `fill`, `duotone`; Tabler `outline` (unsaid) and `filled`. Search first: `design --find-icon "بريد" --out icons.png`. They are for use inside a design; for an app's own icon see `photal-cli guide icons`.

**Textures** lie over a fill of a background, shape or group: `"texture": "paper-warm"`, or `{"name": "pattern-khatam", "scale": 40, "opacity": 12, "blend": "multiply", "tint": "$accent"}`. They are seamless. A texture under words stays faint, or the checker says `contrast`.

## SVG

`--out mark.svg` keeps shapes, gradients, shadows, clips and type as vectors. Type is outlines, right everywhere; `--svg-text live` keeps it as text, which needs its font where it is opened. A bevel or a metal finish has no SVG equal: it is embedded as a picture over its shape and named in the answer; `--svg-flat` leaves it out. `convert` writes SVG from any document the same way.

## What makes it look professional

- One or two families, three text sizes far apart, one accent colour.
- Group things and set gaps; do not place each element by hand.
- Text over a photo needs a `scrim`. A shadow alone rarely gives enough contrast.
- Give a title `fit` with `maxLines` rather than a guessed size, so variants work too.
- Arabic families that work well: Cairo, Tajawal, Alexandria, IBM Plex Sans Arabic, Amiri. `--list fonts` shows what is installed.

## Example 1: an Arabic poster in three sizes

Needs `photo.jpg` and `pin.svg` beside it.

```json
{
  "size": "portrait", "direction": "rtl", "margin": 80,
  "theme": {
    "font": "Alexandria",
    "colors": {"text": "#fff6e9", "sun": "#ffc66e", "ink": "#2a1530"},
    "text": {"title": {"weight": 800, "fit": [90, 200], "lineHeight": 1.5, "shadow": "medium"}, "body": {"size": 36, "lineHeight": 1.6}}
  },
  "background": {
    "image": "photo.jpg", "focus": "center",
    "scrim": {"linear": [[0, "#1a123899"], [42, "#3a0f2a99"], [60, "#2a0f2a40"], [100, "#120a1ee6"]]}
  },
  "elements": [
    {"type": "group", "name": "head", "at": "top-right", "width": 800, "gap": 56, "elements": [
      {"type": "text", "name": "kicker", "style": "body", "weight": 600, "color": "$sun", "text": "مهرجان الصحراء · الدورة الثالثة"},
      {"type": "text", "name": "title", "style": "title", "width": "fill", "maxLines": 2, "text": ["ليالٍ ", {"text": "تحت", "color": "$sun"}, " النجوم"]}
    ]},
    {"type": "group", "name": "foot", "at": "bottom", "width": "fill", "gap": 48, "align": "stretch", "elements": [
      {"type": "text", "name": "lead", "style": "body", "text": "ثلاث ليالٍ من الموسيقى والشعر وقصص البادية، حول نار واحدة وسماء لا تنتهي."},
      {"type": "shape", "name": "rule", "shape": "line", "fill": "$text/35", "thickness": 2},
      {"type": "group", "name": "row", "layout": "row", "justify": "between", "elements": [
        {"type": "group", "name": "place", "layout": "row", "gap": 18, "elements": [
          {"type": "icon", "src": "pin.svg", "size": 46, "color": "$sun"},
          {"type": "text", "style": "body", "weight": 600, "text": "العُلا، ١٢ – ١٤ فبراير"}
        ]},
        {"type": "group", "name": "button", "padding": [34, 52], "fill": "$sun", "radius": "full", "elements": [
          {"type": "text", "style": "body", "weight": 700, "color": "$ink", "text": "احجز مقعدك"}
        ]}
      ]}
    ]}
  ],
  "variants": [
    {"name": "story", "size": "story", "elements": {"head": {"width": 860}}},
    {"name": "square", "size": "post", "elements": {"lead": null}}
  ]
}
```

## Example 2: a slide of cards, English and Arabic

```json
{
  "size": "slide", "margin": 96,
  "theme": {
    "font": ["Inter", "Cairo"],
    "colors": {"text": "#0f172a", "muted": "#5b6780", "brand": "#4f46e5", "good": "#047857"},
    "text": {
      "label": {"size": 32, "weight": 500, "color": "$muted"},
      "number": {"size": 110, "weight": 800, "tracking": -30},
      "delta": {"size": 30, "weight": 700, "color": "$good"}
    }
  },
  "background": {"linear": ["#eef2ff", "#f8fafc"], "angle": 160},
  "elements": [
    {"type": "group", "name": "page", "at": "center", "width": "fill", "gap": 72, "align": "stretch", "elements": [
      {"type": "group", "name": "header", "layout": "row", "justify": "between", "align": "end", "elements": [
        {"type": "text", "name": "headline", "text": "Growth held through Q3", "size": 84, "weight": 800, "tracking": -20},
        {"type": "text", "name": "period", "text": "Jul – Sep 2026", "style": "label"}
      ]},
      {"type": "group", "name": "cards", "layout": "row", "gap": 36, "align": "stretch", "elements": [
        {"type": "group", "name": "users", "grow": 1, "padding": 52, "gap": 44, "fill": "#ffffff", "radius": 28, "shadow": "soft", "elements": [
          {"type": "text", "text": "Active users", "style": "label"},
          {"type": "text", "text": "48.2K", "style": "number"},
          {"type": "text", "text": "+12% vs Q2", "style": "delta"}
        ]},
        {"type": "group", "name": "revenue", "grow": 1, "padding": 52, "gap": 44, "fill": "#ffffff", "radius": 28, "shadow": "soft", "elements": [
          {"type": "text", "text": "Revenue", "style": "label"},
          {"type": "text", "text": ["$1.9", {"text": "M", "color": "$muted"}], "style": "number"},
          {"type": "text", "text": "+8% vs Q2", "style": "delta"}
        ]},
        {"type": "group", "name": "satisfaction", "grow": 1, "direction": "rtl", "padding": 52, "gap": 44, "radius": 28, "shadow": "medium",
         "fill": {"linear": ["#4f46e5", "#3730a3"], "angle": 150}, "elements": [
          {"type": "text", "text": "رضا العملاء", "style": "label", "color": "#e0e7ff"},
          {"type": "text", "text": "94%", "style": "number", "color": "#ffffff"},
          {"type": "text", "text": "أعلى نتيجة حتى الآن", "style": "delta", "color": "#ffffff"}
        ]}
      ]},
      {"type": "group", "name": "progress", "gap": 28, "align": "stretch", "elements": [
        {"type": "text", "text": "Yearly target: 84% reached", "style": "label"},
        {"type": "group", "name": "track", "layout": "row", "height": 24, "fill": "$brand/18", "radius": "full", "elements": [
          {"type": "shape", "name": "done", "width": "84%", "height": 24, "fill": "$brand", "radius": "full"}
        ]}
      ]}
    ]}
  ]
}
```

## Example 3: an app store shot

Needs `screen.png`, a phone screenshot (1170 x 2532).

```json
{
  "size": "app-store-iphone", "direction": "rtl", "margin": [170, 110, 110, 110],
  "theme": {"font": "IBM Plex Sans Arabic", "colors": {"text": "#ffffff"}},
  "background": {"linear": ["#0b5f47", "#0f8f69"], "angle": 170},
  "elements": [
    {"type": "group", "name": "words", "at": "top", "width": "fill", "gap": 56, "align": "center", "elements": [
      {"type": "text", "name": "title", "text": "كل خطوة تُحسب", "fit": [90, 170], "maxLines": 1, "weight": 700, "width": "fill", "align": "center"},
      {"type": "text", "name": "lead", "text": "هدف يومي واضح، وتقدم تراه لحظة بلحظة", "size": 58}
    ]},
    {"type": "group", "name": "phone", "box": [170, 640, 950, 1995], "padding": 26, "fill": "#0a1512", "radius": 150, "align": "stretch",
     "shadow": {"y": 40, "blur": 120, "opacity": 45}, "elements": [
      {"type": "image", "name": "screen", "src": "screen.png", "width": "fill", "height": "fill", "focus": "top", "radius": 126}
    ]}
  ]
}
```
