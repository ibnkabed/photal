//! IbnKabed build: the transport behind the engine's AI commands (`photal_engine::ibnkabed_ai_cmds`), File › New from Template and
//! the film of a video saved as a PSD: each runs `photal-cli`, which is installed beside this program. An AI request goes as JSON
//! to `photal-cli ai-local`, which works on this machine with the models the user downloaded; `photal-cli models get` downloads
//! one after the user allowed it. A worker thread runs each, so the window never waits; the CLI's error comes back as the
//! message, and a cancelled request ends its program.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::mpsc;

use photal_engine::ibnkabed_ai_cmds::{AiResult, RequestFn, Stop};
use photal_ui_egui::{AiDownload, AiDownloadFn};
use serde_json::Value;

pub fn service() -> RequestFn {
    Box::new(|body: Value, stop: Stop| {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("ai image request".into())
            .spawn(move || {
                let result = request(&body, &stop);
                if let Err(e) = &result {
                    log::warn!("AI image request: {e}");
                }
                let _ = tx.send(result);
            })
            .map_err(|e| format!("Could not start the image request: {e}"))?;
        Ok(rx)
    })
}

/// Downloads the model `id` with `photal-cli models get`.
pub fn download() -> AiDownloadFn {
    Box::new(|id, stop| {
        let (tx, rx) = mpsc::channel();
        let mut cmd = hidden("models")?;
        cmd.args(["get", id]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| format!("Could not start photal-cli: {e}"))?;
        let (news, errors) = (child.stdout.take(), child.stderr.take());
        let told = tx.clone();
        std::thread::spawn(move || {
            for line in news.into_iter().flat_map(|n| BufReader::new(n).lines().map_while(Result::ok)) {
                if let Some(n) = serde_json::from_str::<Value>(&line).ok().and_then(|v| v.get("received")?.as_u64()) {
                    let _ = told.send(AiDownload::Received(n));
                }
            }
        });
        std::thread::spawn(move || {
            let why = std::thread::spawn(move || {
                let mut text = String::new();
                if let Some(mut e) = errors {
                    let _ = e.read_to_string(&mut text);
                }
                text
            });
            let _ = tx.send(AiDownload::Done(finish(&mut child, &stop).and_then(|ok| if ok { Ok(()) } else { Err(said(&why.join().unwrap_or_default())) })));
        });
        Ok(rx)
    })
}

/// Waits for `child`, or ends it when `stop` is set.
fn finish(child: &mut Child, stop: &Stop) -> Result<bool, String> {
    loop {
        if stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Cancelled".into());
        }
        match child.try_wait().map_err(|e| format!("The local models did not finish: {e}"))? {
            Some(status) => return Ok(status.success()),
            None => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }
}

/// The CLI's own error, without its prefix.
fn said(stderr: &str) -> String {
    let why = stderr.trim().trim_start_matches("error: ");
    if why.is_empty() { "The local models failed".to_string() } else { why.to_string() }
}

/// `photal-cli <what>`, with no console flashing over the window.
fn hidden(what: &str) -> Result<Command, String> {
    let mut cmd = Command::new(cli()?);
    cmd.arg(what);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // CREATE_NO_WINDOW
        cmd.creation_flags(0x0800_0000);
    }
    Ok(cmd)
}

/// `photal-cli` in this exe's own folder (both are installed together).
fn cli() -> Result<std::path::PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("Could not find Photal's folder: {e}"))?;
    let name = if cfg!(windows) { "photal-cli.exe" } else { "photal-cli" };
    let path = exe.parent().map(|d| d.join(name)).filter(|p| p.is_file());
    path.ok_or_else(|| format!("{name} is not beside Photal: install Photal again"))
}

/// Lays a template out with `photal-cli design` and gives the document.
pub fn template(name: &str, lang: &str) -> Result<Vec<u8>, String> {
    let file = std::env::temp_dir().join(format!("photal-template-{}-{name}.pcraft", std::process::id()));
    let mut cmd = hidden("design")?;
    cmd.args(["--template", name, "--lang", lang, "--save"]).arg(&file).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let done = cmd.output().map_err(|e| format!("Could not start photal-cli: {e}"))?;
    let bytes = std::fs::read(&file);
    let _ = std::fs::remove_file(&file);
    if !done.status.success() {
        return Err(String::from_utf8_lossy(&done.stderr).trim().to_string());
    }
    bytes.map_err(|e| e.to_string())
}

/// Starts `photal-cli film` on a PSD just saved with a video's frames. It works on its own, also after the window closes, and a
/// film that could not be made leaves the saved PSD as it is.
pub fn film(psd: &str) {
    let Ok(mut cmd) = hidden("film") else { return };
    cmd.arg(psd).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Err(e) = cmd.spawn() {
        eprintln!("the film beside {psd} was not made: {e}");
    }
}

fn request(body: &Value, stop: &Stop) -> AiResult {
    let text = serde_json::to_string(body).map_err(|e| e.to_string())?;
    let mut cmd = hidden("ai-local")?;
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("Could not start the local models: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes()).map_err(|e| format!("Could not send the picture to the local models: {e}"))?;
    }
    // Both pipes are read while it works, so a large answer never blocks it, and Cancel is looked at four times a second.
    let drain = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut bytes);
            }
            bytes
        })
    };
    let said_by = drain(child.stdout.take().map(|p| Box::new(p) as _));
    let errors = drain(child.stderr.take().map(|p| Box::new(p) as _));
    let ok = finish(&mut child, stop)?;
    let (stdout, stderr) = (said_by.join().unwrap_or_default(), errors.join().unwrap_or_default());
    if !ok {
        return Err(said(&String::from_utf8_lossy(&stderr)));
    }
    let reply = String::from_utf8_lossy(&stdout);
    serde_json::from_str(reply.trim()).map_err(|_| "The local models answered without JSON".to_string())
}
