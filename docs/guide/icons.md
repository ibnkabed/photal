# Icons: how to make an app icon or a mark

An icon is **built in layers with `design`**, from a JSON spec. It takes about a second, every colour and place is exactly
what the spec says, and one line changes one part.

The ready icons of `design` (`phosphor:`, `tabler:`) are for inside a poster or a slide, never an app's icon or a mark.

    photal-cli design --spec icon.json --out icon.png
    photal-cli look icon.png --out look.png

## 1. The idea: two things that become one

A plain symbol on a tile looks poor however good its material. Take what the app is about and what it does, and join them
in one object: an envelope whose foot is an open book (sending, school); a folder holding a checklist under a clip with a
book on it (a teacher's file); a wallet with a chart and a coin rising out of it (a budget). Say it in one sentence first.
If it needs "and also", drop something.

## 2. The drawing: 8 to 20 parts, from the back to the front

- **One main object, large:** it fills 65 to 75% of the tile, low and centred, with the rest rising out of it.
- **Overlap makes the depth.** Back sheets, the thing inside, the front that holds it, then a clip, badge or clasp on top.
  Each part covers a piece of the one behind, so each drops its shadow on it. Parts side by side look flat.
- **Free outlines:** `"path"` is SVG path data in the canvas's own pixels (1024 x 1024), so parts meet exactly. Round every
  corner with a `Q`: `H830 Q850 500 850 550`. A sharp corner looks cut from paper.
- **Small truths:** lines on a page, a fold, a seam, a stud. Three to six of them, no more.
- **Lines and check marks** are an open path with a `stroke`: round ends come by themselves.
- **Colours:** a dark tile (two close tones), one family for the object, one accent (gold, orange) in one or two small
  places. Every large fill is a gradient, lighter where the light is: `{"linear": ["#2f9fd6", "#0c3a94"]}`.

## 3. The finish: a name on every part

`"finish"` turns a flat part into a made one: a lit edge, a shaded foot, a soft bevel and a shadow, all from the part's own
colours, and thinner on small parts.

| Finish | For |
|---|---|
| `tile` | The ground tile |
| `satin` | Nearly every coloured part: folders, sheets, leather, plastic |
| `card` | White and pale things: paper, letters, cards |
| `inset` | What is pressed in: text lines on a page, badges, slots |
| `gold`, `silver`, `copper` | Accents: a coin, stud, check mark, star. They bring their own colours, to lines too |
| `glass` | A clear part over others: give it a fill with alpha, `"#7cc4ff66"` |
| `neon` | A lit screen line or lamp |

- `{"name": "satin", "depth": 130}` is deeper (the front object, the coin); 60 is shallower (thin pages).
- `"light"` at the top of the spec (`top`, `top-left`, `top-right`) turns the light of every finish together.
- Single parts, over a finish or alone: `rim` (a colour, or `{"color", "width"}`), `bevel` (`{"size", "depth", "soften",
  "highlight", "shade"}`), `innerShadow`, `innerGlow`, `glow`. `"shadow": false` drops the finish's shadow.
- `"blur"` on a shape makes a soft light or shade: a glow on the floor under a floating thing, a trail behind an arrow.
- `"clipped": true` shows a part only inside the one right under it: a stripe, a shine, a pattern on a folder.

## 4. The small sizes: a second drawing of the same icon

At 16 to 24 pixels details turn to mud. A `variants` entry named `small` drops the small parts (`null`), enlarges the main
two or three, and takes the finish off the large ones. It is written beside the first as `icon-small.png`, and is what the
`.ico` holds at 24 pixels and below.

## 5. Before it is delivered

1. `look` it large: no part floats, no corner is sharp, edges meet, the light comes from one side.
2. `look` it beside other app icons, and at 48 and 16 pixels: still known at a glance, on a light and on a dark ground?
3. Compare with the example below. If yours looks flatter: more overlap, gradients on every fill, a finish on every part.
4. Keep the spec beside the icon in the project: it is the master.

A flat one-colour mark is the same work without finishes. Letters are a `text` element.

## A whole icon, large and small

```json
{"size": "app-icon", "background": "transparent",
 "elements": [
   {"name": "tile", "shape": "rect", "box": [24, 24, 976, 976], "radius": 218, "fill": {"linear": ["#0e5146", "#052b27"]}, "finish": "tile", "shadow": false},
   {"name": "note back", "path": "M330 236L742 196Q766 194 768 218L790 480L312 520L306 264Q306 238 330 236Z", "fill": {"linear": ["#7fe0b0", "#2f9f78"]}, "finish": "satin"},
   {"name": "note", "path": "M286 312L712 282Q738 280 740 306L752 560H270L262 340Q262 314 286 312Z", "fill": {"linear": ["#eafff4", "#b4e6cf"]}, "finish": "card"},
   {"name": "bar 1", "shape": "rect", "box": [330, 440, 54, 120], "radius": [12, 12, 0, 0], "fill": {"linear": ["#38b88a", "#1b7c5e"]}, "finish": "satin"},
   {"name": "bar 2", "shape": "rect", "box": [414, 394, 54, 166], "radius": [12, 12, 0, 0], "fill": {"linear": ["#38b88a", "#1b7c5e"]}, "finish": "satin"},
   {"name": "bar 3", "shape": "rect", "box": [498, 344, 54, 216], "radius": [12, 12, 0, 0], "fill": {"linear": ["#38b88a", "#1b7c5e"]}, "finish": "satin"},
   {"name": "coin", "shape": "circle", "box": [560, 250, 230, 230], "fill": "#d9a03a", "finish": {"name": "gold", "depth": 130}},
   {"name": "coin ring", "shape": "circle", "box": [588, 278, 174, 174], "fill": {"linear": ["#c98f2c", "#f0c765"]}, "finish": "inset"},
   {"name": "star", "shape": "star", "sides": 5, "ratio": 50, "radius": 6, "box": [624, 308, 102, 102], "fill": "#d9a03a", "finish": "gold"},
   {"name": "wallet", "path": "M220 500H800Q850 500 850 550V776Q850 836 790 836H234Q174 836 174 776V546Q174 500 220 500Z", "fill": {"linear": ["#c5763f", "#6d3416"]}, "finish": {"name": "satin", "depth": 130}},
   {"name": "seam", "path": "M206 534H818M206 802H818", "stroke": {"width": 5, "color": "#f0b07a"}, "opacity": 55},
   {"name": "strap", "path": "M690 604H866Q890 604 890 628V712Q890 736 866 736H690Q624 736 624 670Q624 604 690 604Z", "fill": {"linear": ["#dc8d52", "#8a4520"]}, "finish": "satin"},
   {"name": "stud", "shape": "circle", "box": [660, 634, 72, 72], "fill": "#d9a03a", "finish": "gold"}
 ],
 "variants": [{"name": "small", "elements": {"note back": null, "bar 1": null, "bar 2": null, "bar 3": null, "coin ring": null, "star": null, "seam": null, "stud": null, "note": {"finish": null}, "coin": {"box": [470, 190, 330, 330]}, "wallet": {"box": [120, 470, 784, 410], "finish": null}, "strap": {"box": [600, 590, 350, 170], "finish": null}}}]}
```
