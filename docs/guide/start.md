# photal-cli: pictures, designs and films from the command line

`photal-cli` is Photal without its window. It opens, edits and converts pictures, lays out designs, and cuts films, on this
machine. It needs no account and no network, but for the one download of an AI tool's model that you ask for yourself.
It is written for people, scripts and AI assistants alike: every command answers with one line of JSON.

`photal-cli <command> --help` lists a command's options. `photal-cli guide <topic>` prints the rest of this guide: `icons`,
`design`, `montage`.

## Which command

| You need | Command |
|---|---|
| A poster, cover, thumbnail, post, card, slide, store shot, anything with words | `design` (JSON spec) |
| An app icon or mark, by `guide icons` | `design` (JSON spec) |
| A ready design to fill in; a ready icon or texture | `design --template`; `design --find-icon`, `design --list textures` |
| A finished video: clips, stills, titles, transitions, music, voice, subtitles | `montage` (JSON timeline) |
| To see a result: a preview, versions side by side, a part at full size, a video's frames | `look` |
| A subject on transparency; one thing selected as a mask | `cutout`; `select` |
| Something taken out of a picture | `erase` |
| A larger picture | `upscale` |
| The AI tools' models: what is here; download one; delete one | `models list`; `models get`; `models remove` |
| A still that moves like a camera shot; a clip with a film look | `move`; `cinema` |
| The video inside a document as an MP4 | `film` |
| Another format or size; a document's layers as JSON | `convert`; `info` |
| Any of the editor's 1000+ commands, in order; the same steps on a folder | `run --script steps.json`; `batch` |
| The names and parameters of the editor's commands | `commands --json --filter blur` |
| An AI assistant or another program driving the editor | `mcp`; `serve` |

## How to work

1. **Decide before making.** One idea, one focal point, two typefaces at most, three colours and one accent, a clear
   order of sizes (title at least twice the body). Leave room for the title in the picture itself.
2. **Write the spec to a file** and keep it: the next change is an edit of the spec, not a new start.
3. **Render, then look.** `issues` in the answer lists what the checker found. Then `look <file> --out look.png` and open
   it. A clean check is not a good design: judge it.
4. **Look at the parts.** `look poster.png --region x,y,w,h --out part.png` shows text edges, joins and faces at full size.
   For a film, `look film.mp4 --frames 12 --out frames.png`, and `--at 3.9,4,4.1` around a cut.
5. **Fix and render again** until nothing bothers you. Two or three rounds are normal.
6. **Keep** the flat file, and the `.psd` or `.pcraft` for changes by hand.

## `look`

    photal-cli look a.png b.png c.png --out sheet.png            versions side by side
    photal-cli look page.psd --region 200,100,800,600 --out part.png
    photal-cli look film.mp4 --at 0.5,3,7.25 --out frames.png

## `run`

Steps in a file need no shell quoting:

    [["layer.newAdjustmentLayer.vibrance", {"vibrance": 25}],
     ["filter.sharpen.unsharpMask", {"amount": 60, "radius": 1.2, "threshold": 2}]]

    photal-cli run photo.jpg --script steps.json --out photo-2.jpg

The original is never overwritten unless `--in-place` is given.

## The AI tools

`cutout`, `select`, `erase` and `upscale` use small free models that run on this machine. None comes with the program:

    photal-cli models list                    what each one is, its size, licence and source
    photal-cli models get cutout              downloads it once, and checks it
    photal-cli cutout photo.jpg --out subject.png

    photal-cli select photo.jpg --point 640,410 --out mask.png
    photal-cli erase photo.jpg --region mask.png --out clean.png
    photal-cli upscale photo.jpg --scale 2 --out large.png

The window asks before the same download, and both share the models. After it they work without a network. A model's result
is judged by eye, edges and faces above all.

## Films need FFmpeg

`montage`, `move`, `cinema`, `film` and `look` on a video use [FFmpeg](https://ffmpeg.org/download.html), which is not part of
Photal. Put `ffmpeg` and `ffprobe` on the PATH or beside `photal-cli`, or name them in `PHOTAL_FFMPEG` and `PHOTAL_FFPROBE`.

## A video layer in a PSD

`convert film.pcraft film.psd` (and every other save to `.psd` or `.psb`) keeps every frame: a layer each, lossless, in a group
named after the video layer, with a frame animation that says how long each is shown, and writes the film beside it as
`film.mp4`. Opened here it is a video layer again, with the same frames and times. `--psd-video shown` keeps the shown frame
alone, a much smaller file. It is a frame animation, not Photoshop's own video layer, whose format is not published.
