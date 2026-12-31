# photal-cli montage

A finished video from one JSON timeline: clips, stills, cards, transitions, titles, subtitles, music, voice and effects.

```
photal-cli montage --spec timeline.json --out film.mp4 [--preview] [--range 12-18] [--check]
```

| Option | Does |
|---|---|
| `--spec` | The timeline, or `-` to read it from the input |
| `--out` | `.mp4` or `.mov`: H.264 BT.709, AAC 48 kHz stereo 256k, constant frame rate, faststart |
| `--preview` | 640 px on the long side: the same cuts, texts and sound, several times faster |
| `--range 12-18` | Renders only those seconds of the film |
| `--check` | Exit 1 when `issues` is not empty |

Work in this order: `--preview`, read `issues`, look at a few frames (`look film.mp4 --frames 12 --out frames.png`), `--range` on what you change, then the full film.

Rules of the spec: every time is in **seconds**; relative paths start at the spec's folder; an unknown key or a bad value is an error that names its JSON path and what is allowed (all problems at once, before anything is rendered); `"note"` is free for comments anywhere. A **share** is 0 to 1 of the frame. Pixels are of the film's full size, also in a preview.

## Top level

| Key | Value (default) |
|---|---|
| `size` | `720p` `1080p` `1440p` `4k` `short` (1080x1920) `square` `portrait` (1080x1350), or `[w, h]` even (`1080p`) |
| `fps` | Whole number (30) |
| `quality` | H.264 quality 1-40, lower is better (18) |
| `theme` | `font`, `title_font`, `color`, `accent`, `background` (bars behind `contain`) |
| `fit` | How another shape fills the frame: `cover`, `contain` (bars), `blur` (over its own blurred picture) (`cover`) |
| `safe` | `[top, right, bottom, left]` shares texts stay out of (landscape .06 .05 .07 .05; vertical .10 .06 .20 .06, clear of the app's buttons) |
| `transition`, `grade` | Defaults for every scene |
| `scenes` | Required, played in order |
| `overlays`, `subtitles`, `audio` | Below |
| `beats` | `[0.5, 1, ...]` or `{"bpm", "offset", "every"}`: cuts move to the nearest beat their scene can reach. `"snap": false` on a scene keeps it |
| `fade_in`, `fade_out` | The whole film from and to black, sound included (0) |

Colours: `#rgb` `#rrggbb` `#rrggbbaa` or black white red orange yellow green teal blue purple pink gray.

## Scenes

Exactly one of:

- `"video"`: `in`, `out` or `seconds` (of the film), `speed` (0.1-20, the pitch is kept), `smooth` (makes the frames between in slow motion; slow to render), `mute`, `gain_db`, `speech` (true: its sound is a voice, levelled, and the music gives way to it).
- `"still"`: `seconds` (4).
- `"color"`, or `"gradient": [from, to]` with `angle` (0 left to right, 90 top to bottom): `seconds` (4).

Also: `fit`; `crop` `[x, y, w, h]` shares of the source; `focus` `[x, y]` (what a cover keeps, where a push aims); `snap`; `overlays` (timed from the scene's start, they come and go with it); and:

- `camera`: `none` `push` `pull` `left` `right` `up` `down`, or `{"move", "amount" 0-0.5 (0.08), "ease": linear in out in-out, "focus"}`. Works on clips and cards too.
- `grade`: `exposure` (stops, -4..4), `contrast` `saturation` `temperature` (-1..1), `lut` (`.cube`), `lut_strength` (0-1), `vignette` (0-1), `grain` (0-10). `false` drops the film's default.
- `transition` to the next scene: a name, or `{"type", "seconds" (0.5), "direction": left right up down}`. Types: `cut` `crossfade` `dip-black` `dip-white` `wipe` `slide` `zoom` `blur`. Both scenes share its frames, so the film gets shorter by its length, and the sounds cross with the pictures.

## Overlays

On the film (`overlays`) or in a scene. All take `start` (0), `end` or `seconds` (to the end), `enter`, `exit`, `opacity`.

`enter`, `exit`: a name or `{"type", "seconds", "from"}`: `none` `fade` `rise` `slide` (`from` a side) `pop`; to enter also `type` (typewriter, whole letters, Arabic joins never break) and `words`.

Place: `at` = `center` `top` `bottom` `left` `right` `top-left` `top-right` `bottom-left` `bottom-right` inside the safe area, or `[x, y]` shares for the middle; `offset` `[right, down]` shares.

- `"text"` (`\n` breaks a line; `sub` is a smaller second line). `style`: `title` (large, centred), `lower-third` (box and accent bar, on the side the text reads from), `caption` (the default), `label` (pill in a corner), `plain`. Then override: `font` `weight` (100-1000) `size` (px) `color` `accent` `align` (start center end left right) `line_height` `width` (share of the safe width) `shadow` (false, true, 0-1) `stroke` (true, px, or `{"width", "color"}`) `box` (false, true, colour, or `{"color", "radius", "padding", "bar"}`) `emphasis` (words in the accent colour) `highlight` (`none` `color` `box`: the word being said) `words` (`[[start, end], ...]`, one per word, on the same clock as `start`; shared by letters when left out).
- `"image"` (PNG with alpha is fine) or `"video"` (`in` `out` `speed`; silent unless `gain_db` is given): `width` and/or `height` as shares (0.25 wide), `crop` `focus` `radius` `shadow` `border` `{"width", "color"}`.
- `"progress": true`: `color` `box` (its track) `size` (px) `at` top/bottom `direction` ltr/rtl.

Any family that comes with Photal or is on the machine works. For Arabic with Latin: IBM Plex Sans Arabic (default), Cairo, Tajawal, Almarai, Alexandria. A font without the text's letters is an error.

## Subtitles

`file` (SRT or VTT) or `cues` `[{"start", "end", "text", "words"}]`; `shift` seconds; `lines` (2): a longer cue is cut into several, after a mark where it can; `highlight`; `write_srt` (true writes `film.srt` beside the film); `burn` (false only writes the file); and every look key of a text but `style`.

## Audio

Volumes are in dB (`gain_db`, 0 = as is). Voice and music are first brought to a level, so the source's loudness does not matter.

- `music`: one or a list: `file` `start` `end` `in` `out` `loop` (true when it is too short) `fade_in` (0.5) `fade_out` (1.5) `level` (-20 LUFS, `false` = as is) `duck` (dB it gives way under a voice: 10, `false` = never).
- `voice`: one or a list: `file` `start` `in` `out` `speed` `fade_in` `fade_out` `level` (-16).
- `sfx`: one or a list: `file` `start` `in` `out` `gain_db`.
- `scenes`: the clips' own sound: `gain_db`, `duck` (8).
- `loudness`: the film's: `{"target": -14, "peak": -1}`, a number, or `false`.

## The answer

One JSON line: `ok`, `out`, `seconds`, `picture_seconds`, `sound_seconds`, `film_seconds`, `width`, `height`, `fps`, `frames`, `bytes`, `loudness` (`lufs`, `peak_dbtp`), `scenes` (`start`, `end` on the timeline), `srt`, and `issues`, from the spec and from reading the finished file back: black, frozen or flashing picture nobody asked for, silence, clipping, a wrong length, a clip that ran out, a source enlarged beyond its pixels, a text outside the safe area, too short to read (over 20 letters a second), lying on another, or too close in brightness to the picture.

## Examples

A landscape demo: title, lower third, small video, music under a voice.

```json
{
  "size": "1080p", "fps": 30,
  "theme": {"font": "IBM Plex Sans Arabic", "title_font": "Alexandria", "accent": "#ffc107"},
  "transition": {"type": "crossfade", "seconds": 0.5},
  "scenes": [
    {"gradient": ["#14213d", "#1d3557"], "angle": 60, "seconds": 4, "transition": {"type": "zoom", "seconds": 0.6},
     "overlays": [{"text": "Edit films from a file", "sub": "One spec, one command, one finished film", "style": "title", "emphasis": ["film", "films"], "start": 0.2}]},
    {"video": "src/mandel.mp4", "in": 1, "out": 5, "camera": "push", "grade": {"contrast": 0.2, "saturation": 0.1, "vignette": 0.3},
     "transition": {"type": "wipe", "seconds": 0.6, "direction": "right"},
     "overlays": [{"text": "سارة العلي", "sub": "مصممة واجهات", "style": "lower-third", "start": 0.7, "end": 3.4}]},
    {"video": "src/test1080.mp4", "seconds": 2.5, "speed": 1.5, "transition": "dip-black"},
    {"still": "src/still.png", "seconds": 3.5, "camera": {"move": "right", "amount": 0.1}, "grade": {"temperature": 0.3},
     "overlays": [{"image": "src/logo.png", "width": 0.1, "at": "top-right", "enter": "pop", "shadow": true},
                  {"video": "src/test720.mp4", "width": 0.26, "at": "bottom-right", "radius": 24, "border": {"width": 4}, "shadow": 0.6, "start": 0.6, "end": 3}]}
  ],
  "overlays": [{"progress": true}],
  "audio": {
    "music": {"file": "src/music.mp3", "duck": 12},
    "voice": {"file": "src/voice.wav", "start": 4.4},
    "sfx": {"file": "src/whoosh.wav", "start": 3.4, "gain_db": -8},
    "scenes": {"gain_db": -14}
  },
  "fade_out": 0.6
}
```

A vertical short with Arabic subtitles and a moving word highlight.

```json
{
  "size": "short", "fps": 30,
  "theme": {"font": "Cairo", "accent": "#ffd60a"},
  "scenes": [
    {"video": "src/vert.mp4", "seconds": 4, "transition": {"type": "slide", "seconds": 0.4, "direction": "left"}},
    {"video": "src/mandel.mp4", "in": 0, "out": 3.4, "fit": "blur", "transition": {"type": "blur", "seconds": 0.4}},
    {"still": "src/still.png", "seconds": 3, "camera": "pull"}
  ],
  "overlays": [{"text": "ثلاث نصائح للتصوير", "style": "title", "at": "top", "size": 92, "enter": "type", "end": 3.4, "stroke": {"width": 6}}],
  "subtitles": {
    "highlight": "box", "size": 70, "weight": 800, "box": false, "stroke": true, "write_srt": true,
    "cues": [
      {"start": 0.4, "end": 3.6, "text": "أولاً: اختر الضوء المناسب قبل أن تبدأ التصوير"},
      {"start": 4, "end": 6.4, "text": "ثانيًا: ثبّت الكاميرا جيدًا"},
      {"start": 6.8, "end": 9.2, "text": "ثالثًا: جرّب زاوية جديدة كل يوم"}
    ]
  },
  "audio": {"music": {"file": "src/music.mp3"}}
}
```

A talk: speech in the clip, music under it, cuts on the beat, subtitles from a file. Look at one part first with `--preview --range 4-9`.

```json
{
  "size": "720p", "fps": 25,
  "grade": {"contrast": 0.15, "temperature": 0.1},
  "beats": {"bpm": 120, "every": 2},
  "transition": "crossfade",
  "scenes": [
    {"video": "src/clip.mp4", "in": 0.5, "out": 6.4, "speech": true},
    {"still": "src/still.png", "seconds": 3, "camera": {"move": "down", "amount": 0.12}},
    {"color": "#101418", "seconds": 3, "overlays": [{"text": "يتبع في الحلقة القادمة", "style": "title", "enter": "words"}]}
  ],
  "subtitles": {"file": "src/talk.srt", "write_srt": true},
  "audio": {"music": {"file": "src/music.mp3", "duck": 14}},
  "fade_in": 0.5, "fade_out": 1
}
```
