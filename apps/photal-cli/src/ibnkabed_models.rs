//! IbnKabed build: the free models of the AI tools. The program ships without them: the first use of a tool names its model,
//! its size and its source, and only the user's yes downloads it, from a fixed revision on Hugging Face, checked by its
//! SHA-256 before it is used. From then on the tool works without a network. Nothing is ever sent but the request for the file.

use std::io::{Read as _, Write};
use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::error::{CliError, Result};

struct File {
    /// Its name on this machine.
    name: &'static str,
    /// Its place on Hugging Face: `repository/resolve/revision/path`.
    from: &'static str,
    bytes: u64,
    sha256: &'static str,
}

/// A model: what a tool needs, whole.
pub(crate) struct Model {
    pub(crate) id: &'static str,
    title: &'static str,
    licence: &'static str,
    page: &'static str,
    files: &'static [File],
}

macro_rules! at {
    ($repo:literal, $rev:literal, $path:literal) => {
        concat!($repo, "/resolve/", $rev, "/", $path)
    };
}

const MODELS: &[Model] = &[
    Model {
        id: "cutout",
        title: "BiRefNet lite",
        licence: "MIT",
        page: "https://huggingface.co/onnx-community/BiRefNet_lite-ONNX",
        files: &[File {
            name: "birefnet-lite.onnx",
            from: at!("onnx-community/BiRefNet_lite-ONNX", "de15b22ba131738a16dff04aab8bdf8dc32e3ac1", "onnx/model.onnx"),
            bytes: 224_005_088,
            sha256: "5600024376f572a557870a5eb0afb1e5961636bef4e1e22132025467d0f03333",
        }],
    },
    Model {
        id: "fill",
        title: "LaMa",
        licence: "Apache-2.0",
        page: "https://huggingface.co/Carve/LaMa-ONNX",
        files: &[File {
            name: "lama.onnx",
            from: at!("Carve/LaMa-ONNX", "c3c0c9e468934d62e79c329e35d82dd09ff8c444", "lama_fp32.onnx"),
            bytes: 208_044_816,
            sha256: "1faef5301d78db7dda502fe59966957ec4b79dd64e16f03ed96913c7a4eb68d6",
        }],
    },
    Model {
        id: "select",
        title: "SAM 2.1 tiny",
        licence: "Apache-2.0",
        page: "https://huggingface.co/onnx-community/sam2.1-hiera-tiny-ONNX",
        files: &[
            File {
                name: "vision_encoder.onnx",
                from: at!("onnx-community/sam2.1-hiera-tiny-ONNX", "b9034919d2d898944252ac8984061e0efa48ed21", "onnx/vision_encoder.onnx"),
                bytes: 354_238,
                sha256: "4f30aacd3aaefbca81a0b7fe4c1fc96345570ea0a6f80ced599493d1b3be2e8c",
            },
            File {
                name: "vision_encoder.onnx_data",
                from: at!("onnx-community/sam2.1-hiera-tiny-ONNX", "b9034919d2d898944252ac8984061e0efa48ed21", "onnx/vision_encoder.onnx_data"),
                bytes: 134_084_864,
                sha256: "e83df9866a5afe68ea7f0f721f18f65137fc3acbf0da1c74e946d363e09c69cc",
            },
            File {
                name: "prompt_encoder_mask_decoder.onnx",
                from: at!("onnx-community/sam2.1-hiera-tiny-ONNX", "b9034919d2d898944252ac8984061e0efa48ed21", "onnx/prompt_encoder_mask_decoder.onnx"),
                bytes: 213_114,
                sha256: "874414704c5d686db7d206a35f6e15d26563d50c8c4468fccc6739bd7e491dcf",
            },
            File {
                name: "prompt_encoder_mask_decoder.onnx_data",
                from: at!("onnx-community/sam2.1-hiera-tiny-ONNX", "b9034919d2d898944252ac8984061e0efa48ed21", "onnx/prompt_encoder_mask_decoder.onnx_data"),
                bytes: 20_958_208,
                sha256: "e9874d900dd4134ed60eab1e97910327c2419e0b2954485d8fd6e7f1a1470f47",
            },
        ],
    },
    Model {
        id: "upscale",
        title: "Real-ESRGAN x2",
        licence: "BSD-3-Clause",
        page: "https://huggingface.co/facefusion/models-3.0.0",
        files: &[File {
            name: "realesrgan-x2.onnx",
            from: at!("facefusion/models-3.0.0", "728b9659bd9691bf32cbf7f61af478d94b7ba81e", "real_esrgan_x2.onnx"),
            bytes: 69_552_244,
            sha256: "5be2d62ab3b0357986efb20a19638334c0e7a2a055ccbc52c77063da0482b3bb",
        }],
    },
    Model {
        id: "upscale4",
        title: "Real-ESRGAN x4",
        licence: "BSD-3-Clause",
        page: "https://huggingface.co/facefusion/models-3.0.0",
        files: &[File {
            name: "realesrgan-x4.onnx",
            from: at!("facefusion/models-3.0.0", "728b9659bd9691bf32cbf7f61af478d94b7ba81e", "real_esrgan_x4.onnx"),
            bytes: 69_539_503,
            sha256: "afa7fa42eed0315a3d7b2a54e79e4e44a672d3c0889c2828c4f84c9ab91edb0b",
        }],
    },
];

impl Model {
    fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }

    fn here(&self, dir: &Path) -> bool {
        self.files.iter().all(|f| whole(&dir.join(f.name), f.bytes))
    }
}

fn err(m: impl Into<String>) -> CliError {
    CliError::Other(m.into())
}

/// A file arrives under another name and is checked before it takes its own, so its size is enough to know it.
fn whole(path: &Path, bytes: u64) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == bytes)
}

/// Where the models are kept: the user's own data folder, or `PHOTAL_MODELS_DIR`.
pub(crate) fn folder() -> Result<PathBuf> {
    photal_engine::ibnkabed_ai_cmds::models_folder().ok_or_else(|| err("no folder for this user's data was found (set PHOTAL_MODELS_DIR)"))
}

/// The file `name`, when its model was downloaded whole.
pub(crate) fn model(name: &str) -> Result<PathBuf> {
    let m = MODELS.iter().find(|m| m.files.iter().any(|f| f.name == name)).ok_or_else(|| err(format!("no model has {name}")))?;
    let dir = folder()?;
    if m.here(&dir) {
        return Ok(dir.join(name));
    }
    Err(err(format!(
        "{} is not on this machine yet: `photal-cli models get {}` downloads it once ({} MB, {}, {})",
        m.title,
        m.id,
        m.bytes().div_ceil(1_000_000),
        m.licence,
        m.page
    )))
}

/// The free models of the AI tools: what they are, which are here, and downloading one
#[derive(Args)]
pub(crate) struct ModelsArgs {
    #[command(subcommand)]
    pub(crate) what: Option<What>,
}

#[derive(Subcommand)]
pub(crate) enum What {
    /// Every model: its size, licence, source and whether it is on this machine (the default)
    List,
    /// Downloads a model (cutout, fill, select, upscale, upscale4) and checks it
    Get { id: String },
    /// Deletes a model from this machine
    Remove { id: String },
}

fn by_id(id: &str) -> Result<&'static Model> {
    MODELS.iter().find(|m| m.id == id).ok_or_else(|| err(format!("no model `{id}`: {}", MODELS.iter().map(|m| m.id).collect::<Vec<_>>().join(", "))))
}

pub(crate) fn models(a: &ModelsArgs, out: &mut dyn Write) -> Result {
    let dir = folder()?;
    match a.what.as_ref().unwrap_or(&What::List) {
        What::List => {
            let all: Vec<Value> = MODELS
                .iter()
                .map(|m| json!({"id": m.id, "title": m.title, "bytes": m.bytes(), "licence": m.licence, "source": m.page, "here": m.here(&dir)}))
                .collect();
            writeln!(out, "{}", json!({"folder": dir, "models": all}))?;
        }
        What::Get { id } => {
            let m = by_id(id)?;
            get(m, &dir, out)?;
            writeln!(out, "{}", json!({"ok": true, "id": m.id, "folder": dir}))?;
        }
        What::Remove { id } => {
            let m = by_id(id)?;
            for f in m.files {
                match std::fs::remove_file(dir.join(f.name)) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                    _ => {}
                }
            }
            writeln!(out, "{}", json!({"ok": true, "removed": m.id}))?;
        }
    }
    Ok(())
}

/// A half-made file, gone when the download does not finish.
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Downloads what `m` lacks. Each step is one JSON line (`received`, `total`), flushed, for the window's progress bar.
fn get(m: &Model, dir: &Path, out: &mut dyn Write) -> Result {
    std::fs::create_dir_all(dir)?;
    let total = m.bytes();
    let mut received = 0u64;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_connect(Some(std::time::Duration::from_secs(30)))
        .user_agent(concat!("Photal/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    for f in m.files {
        let target = dir.join(f.name);
        if whole(&target, f.bytes) {
            received += f.bytes;
            continue;
        }
        let part = Part(dir.join(format!("{}.{}.part", f.name, std::process::id())));
        let url = format!("https://huggingface.co/{}", f.from);
        let mut answer = agent.get(&url).call().map_err(|e| err(format!("could not download {}: {e}", m.title)))?;
        let mut body = answer.body_mut().with_config().limit(f.bytes + 1).reader();
        let mut file = std::fs::File::create(&part.0)?;
        let (mut sum, mut got, mut told) = (Sha256::new(), 0u64, 0u64);
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = body.read(&mut buf).map_err(|e| err(format!("the download of {} stopped: {e}", m.title)))?;
            let Some(new) = buf.get(..n).filter(|b| !b.is_empty()) else { break };
            sum.update(new);
            file.write_all(new)?;
            got += n as u64;
            if got - told >= 1_000_000 {
                told = got;
                writeln!(out, "{}", json!({"received": received + got, "total": total}))?;
                out.flush()?;
            }
        }
        file.sync_all()?;
        drop(file);
        if got != f.bytes || hex(&sum.finalize()) != f.sha256 {
            return Err(err(format!("{} did not arrive whole, so it was thrown away: try again", m.title)));
        }
        std::fs::rename(&part.0, &target)?;
        received += f.bytes;
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_is_pinned_and_named_once() {
        let mut names = std::collections::BTreeSet::new();
        for f in MODELS.iter().flat_map(|m| m.files) {
            assert!(names.insert(f.name), "{}", f.name);
            assert!(f.sha256.len() == 64 && f.from.split('/').nth(3).is_some_and(|r| r.len() == 40), "{}", f.name);
        }
        for m in photal_engine::ibnkabed_ai_cmds::TOOL_MODELS {
            let own = by_id(m.id).unwrap();
            assert_eq!((own.bytes(), own.title, own.licence, own.page), (m.bytes, m.title, m.licence, m.page), "{}", m.id);
            assert_eq!(own.files.iter().map(|f| f.name).collect::<Vec<_>>(), m.files, "{}", m.id);
        }
    }

    #[test]
    fn a_hash_is_written_as_the_table_has_it() {
        assert_eq!(hex(&Sha256::digest(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
