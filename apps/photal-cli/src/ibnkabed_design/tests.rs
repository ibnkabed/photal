//! IbnKabed build: `design` from the command line to the pixels.

use serde_json::{Value, json};

use crate::test_support::invoke;

fn run(folder: &std::path::Path, spec: &Value, more: &[&str]) -> (i32, Value, String) {
    let file = folder.join("d.json");
    std::fs::write(&file, spec.to_string()).unwrap();
    let mut args = vec!["design".to_string(), "--spec".into(), file.display().to_string()];
    args.extend(more.iter().map(|m| if m.starts_with("--") || !m.contains('.') { (*m).to_string() } else { folder.join(m).display().to_string() }));
    let r = invoke(&args.iter().map(String::as_str).collect::<Vec<_>>());
    (r.code, serde_json::from_str(&r.stdout).unwrap_or(Value::Null), r.stderr)
}

#[test]
fn a_design_is_drawn_checked_and_kept_editable() {
    let dir = tempfile::tempdir().unwrap();
    let spec = json!({
        "size": [600, 400], "margin": 30, "direction": "rtl",
        "theme": {"colors": {"text": "#101820"}},
        "background": "#f4f1ea",
        "elements": [
            {"type": "group", "name": "card", "fill": "#ffffff", "radius": 24, "padding": 24, "gap": 16, "shadow": "soft", "at": "center", "elements": [
                {"type": "text", "name": "title", "text": ["مرحبا ", {"text": "Photal", "color": "#0a5fd0"}], "size": 48, "weight": 700},
                {"type": "shape", "name": "bar", "fill": "#ff0000", "width": "fill", "height": 10}
            ]}
        ],
        "variants": [{"name": "wide", "size": [800, 400]}]
    });
    let (code, v, e) = run(dir.path(), &spec, &["--out", "d.png", "--save", "d.psd", "--preview", "s.png", "--check"]);
    assert_eq!(code, 0, "{e}\n{v}");
    assert_eq!(v["designs"].as_array().map(Vec::len), Some(2));
    let img = image::open(dir.path().join("d.png")).unwrap().to_rgba8();
    assert_eq!(img.dimensions(), (600, 400));
    assert_eq!(image::open(dir.path().join("d-wide.png")).unwrap().to_rgba8().dimensions(), (800, 400));
    let main = &v["designs"][0]["elements"];
    let bar: Vec<i64> = serde_json::from_value(main[2]["box"].clone()).unwrap();
    assert_eq!(img.get_pixel((bar[0] + bar[2] / 2) as u32, (bar[1] + 5) as u32).0, [255, 0, 0, 255], "the bar is where it is said to be");
    assert_eq!(img.get_pixel(3, 3).0, [0xf4, 0xf1, 0xea, 255]);
    // Right to left: the Arabic word is on the right, the blue Latin one on the left.
    let ink: Vec<i64> = serde_json::from_value(main[1]["ink"].clone()).unwrap();
    let blue = |x0: i64, x1: i64| {
        (x0..x1)
            .flat_map(|x| (ink[1]..ink[1] + ink[3]).map(move |y| (x, y)))
            .filter(|(x, y)| img.get_pixel(*x as u32, *y as u32).0[..3] == [0x0a, 0x5f, 0xd0])
            .count()
    };
    let middle = ink[0] + ink[2] / 2;
    assert!(blue(ink[0], middle) > 100 && blue(middle + ink[2] / 4, ink[0] + ink[2]) == 0);
    // The layered file holds live, named layers.
    let info = invoke(&["info", &dir.path().join("d.psd").display().to_string(), "--compact"]);
    for want in ["\"title\"", "\"card\"", "\"bar\"", "\"Type\"", "\"Shape\""] {
        assert!(info.stdout.contains(want), "{want} in {}", info.stdout);
    }
}

#[test]
fn the_checker_finds_what_a_reader_would() {
    let dir = tempfile::tempdir().unwrap();
    image::RgbImage::from_pixel(40, 40, image::Rgb([90, 90, 90])).save(dir.path().join("tiny.png")).unwrap();
    let spec = json!({
        "size": [600, 400], "background": "#ffffff",
        "elements": [
            {"name": "pale", "type": "text", "text": "Hard to read", "size": 40, "color": "#dddddd", "at": "top"},
            {"name": "long", "type": "text", "text": "Far too much text for this little box", "size": 40, "color": "#000", "box": [50, 100, 200, 50]},
            {"name": "hidden", "type": "text", "text": "Covered", "size": 40, "color": "#000", "box": [300, 200, 200, 60]},
            {"name": "photo", "type": "image", "src": "tiny.png", "box": [300, 180, 100, 100]},
            {"name": "edge", "type": "text", "text": "Edge", "size": 40, "color": "#000", "at": "bottom-left", "bleed": true},
            {"name": "side", "type": "text", "text": "Side", "size": 40, "color": "#000", "at": "left", "offset": [0, 80], "bleed": true},
            {"name": "fine print", "type": "text", "text": "tiny", "size": 6, "color": "#000", "at": "bottom"},
            {"name": "font", "type": "text", "text": "Font", "font": "Popins", "size": 40, "color": "#000", "at": "bottom-right", "allow": ["margin"]}
        ]
    });
    let (code, v, e) = run(dir.path(), &spec, &["--check"]);
    assert_eq!(code, 1, "{e}");
    let found: Vec<String> =
        v["designs"][0]["issues"].as_array().unwrap().iter().map(|i| format!("{}:{}", i["element"].as_str().unwrap(), i["kind"].as_str().unwrap())).collect();
    for want in ["pale:contrast", "long:overflow", "hidden:overlap", "photo:upscale", "edge:canvas", "side:margin", "fine print:small", "font:font"] {
        assert!(found.iter().any(|f| f == want), "{want} in {found:?}\n{v}");
    }
    assert!(!found.contains(&"font:contrast".to_string()), "{found:?}");
}

#[test]
fn a_bad_spec_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (code, _, e) = run(dir.path(), &json!({"size": "post", "elements": [{"type": "text", "text": "x", "sise": 3}]}), &["--out", "d.png"]);
    assert_eq!(code, 1);
    assert!(e.contains("elements[0].sise: unknown key; did you mean \"size\"?"), "{e}");
    assert!(!dir.path().join("d.png").exists());
}

#[test]
fn a_radial_gradient_sits_where_its_center_says() {
    let dir = tempfile::tempdir().unwrap();
    let spec = json!({"size": [400, 400], "background": {"radial": ["#ffffff", "#000000"], "center": [25, 75]}, "elements": []});
    let (code, _, e) = run(dir.path(), &spec, &["--out", "d.png"]);
    assert_eq!(code, 0, "{e}");
    let img = image::open(dir.path().join("d.png")).unwrap().to_rgba8();
    assert!(img.get_pixel(100, 300).0[0] > 245, "{:?}", img.get_pixel(100, 300));
    assert!(img.get_pixel(390, 10).0[0] < 10, "{:?}", img.get_pixel(390, 10));
}

#[test]
fn a_scaled_background_reaches_every_edge() {
    let dir = tempfile::tempdir().unwrap();
    image::RgbImage::from_pixel(977, 613, image::Rgb([20, 20, 20])).save(dir.path().join("dark.png")).unwrap();
    for focus in ["top-left", "bottom-right"] {
        let spec = json!({"size": [400, 300], "background": {"image": "dark.png", "focus": focus}, "elements": []});
        assert_eq!(run(dir.path(), &spec, &["--out", "d.png"]).0, 0);
        let img = image::open(dir.path().join("d.png")).unwrap().to_rgba8();
        assert!(img.pixels().all(|p| p.0[0] <= 21), "{focus}: a light seam at the edge");
    }
}

#[test]
fn arabic_after_figures_keeps_to_the_right_edge() {
    let dir = tempfile::tempdir().unwrap();
    let spec = json!({"size": [600, 300], "direction": "rtl", "background": "#ffffff", "elements": [
        {"type": "text", "text": "٧٢ نبضة", "font": "Cairo", "size": 80, "color": "#000", "box": [100, 100, 400, 100]}]});
    let (code, v, e) = run(dir.path(), &spec, &["--check"]);
    assert_eq!(code, 0, "{e}\n{v}");
    let ink: Vec<i64> = serde_json::from_value(v["designs"][0]["elements"][0]["ink"].clone()).unwrap();
    assert!((ink[0] + ink[2] - 500).abs() <= 3, "{ink:?}");
}

#[test]
fn arabic_figures_alone_read_from_the_right() {
    let dir = tempfile::tempdir().unwrap();
    let draw = |name: &str, more: Value| {
        let mut e = json!({"type": "text", "text": "٥٠٪", "font": "Cairo", "size": 80, "color": "#000", "box": [100, 100, 400, 100], "align": "center"});
        e.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let (code, v, err) = run(dir.path(), &json!({"size": [600, 300], "background": "#ffffff", "elements": [e]}), &["--out", name]);
        assert_eq!(code, 0, "{err}\n{v}");
        image::open(dir.path().join(name)).unwrap().to_rgba8()
    };
    let own = draw("own.png", json!({}));
    assert_eq!(own, draw("rtl.png", json!({"direction": "rtl"})));
    assert_ne!(own, draw("ltr.png", json!({"direction": "ltr"})));
}

#[test]
fn a_button_keeps_its_words_on_one_line_at_any_size() {
    let dir = tempfile::tempdir().unwrap();
    // Widths with every fraction of a pixel, in both directions and beside another text.
    let rows: Vec<Value> = (0..24)
        .map(|i| {
            let size = 20.0 + f64::from(i) * 0.37;
            json!({"type": "group", "layout": "row", "width": "fill", "justify": "between", "elements": [
                {"type": "text", "text": "كل صباح", "font": "Cairo", "size": size, "color": "#000"},
                {"type": "group", "name": format!("b{i}"), "padding": [4, 11], "fill": "#ffcc66", "radius": "full", "elements": [
                    {"type": "text", "text": "زورونا اليوم", "font": "Cairo", "size": size, "color": "#000"}]}]})
        })
        .collect();
    let spec = json!({"size": [700, 1700], "direction": "rtl", "background": "#ffffff", "elements": [
        {"type": "group", "at": "top", "width": "fill", "gap": 12, "elements": rows}]});
    let (code, v, e) = run(dir.path(), &spec, &["--check"]);
    assert_eq!(code, 0, "{e}\n{v}");
    let texts: Vec<&Value> = v["designs"][0]["elements"].as_array().unwrap().iter().filter(|e| e["type"] == "text").collect();
    assert_eq!(texts.len(), 48);
    assert!(texts.iter().all(|t| t["lines"] == 1), "{v}");
}

#[test]
fn an_icon_is_built_from_free_shapes_and_finishes() {
    let dir = tempfile::tempdir().unwrap();
    let spec = |finish: bool| {
        let f = |name: &str| if finish { json!(name) } else { Value::Null };
        json!({"size": [256, 256], "background": "transparent", "elements": [
            {"name": "tile", "shape": "rect", "box": [8, 8, 240, 240], "radius": 56, "fill": "#12265e", "finish": f("tile")},
            // A frame with a hole, drawn where its own numbers say.
            {"name": "frame", "path": "M40 40H216V216H40Z M80 80V176H176V80Z", "fill": "#2060d0", "finish": f("satin")},
            {"name": "stripe", "shape": "rect", "box": [0, 190, 256, 12], "fill": "#ff0000", "clipped": true},
            {"name": "check", "path": "M100 128L122 150L160 108", "stroke": {"width": 14, "color": "#808080"}, "finish": f("gold")}
        ]})
    };
    let draw = |finish: bool| {
        let (code, v, e) = run(dir.path(), &spec(finish), &["--out", "d.png", "--save", "d.psd"]);
        assert_eq!(code, 0, "{e}");
        assert_eq!(v["designs"][0]["elements"][1]["box"], json!([40, 40, 176, 176]));
        image::open(dir.path().join("d.png")).unwrap().to_rgba8()
    };
    let (flat, made) = (draw(false), draw(true));
    assert_eq!(flat.get_pixel(1, 1).0[3], 0, "outside the tile stays clear");
    assert_eq!(flat.get_pixel(60, 128).0, [0x20, 0x60, 0xd0, 255]);
    assert_eq!(flat.get_pixel(90, 90).0, [0x12, 0x26, 0x5e, 255], "the hole shows the tile");
    assert_eq!(flat.get_pixel(128, 196).0, [255, 0, 0, 255], "the clipped stripe is seen in the frame");
    assert_eq!(flat.get_pixel(20, 196).0, [0x12, 0x26, 0x5e, 255], "and not outside it");
    // The finish keeps the colour in the middle, lights the edge that faces the light and shades the far one.
    let sum = |p: &image::Rgba<u8>| p.0[..3].iter().map(|v| i32::from(*v)).sum::<i32>();
    // The lit line is one pixel wide at this size, so the edge rows themselves are read.
    let (top, foot) = (sum(made.get_pixel(128, 40)), sum(made.get_pixel(128, 215)));
    assert!(top > sum(flat.get_pixel(128, 40)) + 200 && foot < sum(flat.get_pixel(128, 215)) - 80, "{top} {foot}");
    assert_eq!(made.get_pixel(128, 60).0, flat.get_pixel(128, 60).0);
    // Gold reaches a line that has no fill.
    let g = made.get_pixel(122, 150).0;
    assert!(g[0] > g[2].saturating_add(60), "{g:?}");
}

#[test]
fn a_wrong_finish_or_path_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let spec = json!({"size": "app-icon", "elements": [
        {"path": "M0 0H10V10Z", "fill": "#fff", "finish": "stain", "clipped": true},
        {"path": "no path", "fill": "#fff"}
    ]});
    let (code, _, e) = run(dir.path(), &spec, &["--out", "d.png"]);
    assert_eq!(code, 1);
    for want in ["did you mean \"satin\"?", "elements[1].path:", "elements[0].clipped: there is no element under it"] {
        assert!(e.contains(want), "{want} in {e}");
    }
}
