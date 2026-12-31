//! What the host lends an ABI v2 filter while it runs (IbnKabed build): a progress call that also
//! says whether the run was cancelled, and read access to the document's pixel layers. Nothing
//! else: still no files, network, clock or randomness, and nothing here can write.

use std::sync::Arc;

use photal_geom::Rect;
use photal_raster::Surface;
use wasmi::{Caller, Linker, Memory};

use crate::runtime::Store as HostStore;

/// The import module name of the calls below.
pub(crate) const MODULE: &str = "photocraft";
const NAMES: [&str; 5] = ["progress", "layer_count", "layer_name", "layer_info", "layer_read"];

pub(crate) fn provides(module: &str, name: &str) -> bool {
    module == MODULE && NAMES.contains(&name)
}

/// A pixel layer of the document, as a filter may read it.
#[derive(Clone, Debug)]
pub struct HostLayer {
    pub name: String,
    pub opacity: f32,
    pub visible: bool,
    /// The layer the filter runs on; its pixels here are those from before the run.
    pub target: bool,
    pub surface: Surface,
}

type Report = dyn Fn(f32) + Send + Sync;
type Cancelled = dyn Fn() -> bool + Send + Sync;

/// The caller's side of one run. The default reports to nobody, is never cancelled and has no
/// layers to read.
#[derive(Clone, Default)]
pub struct Host {
    /// Told the fraction of the run done, `0.0..=1.0`, from several threads and out of order.
    pub progress: Option<Arc<Report>>,
    /// Asked between instruction slices and bands, for plug-ins of either ABI version.
    pub cancelled: Option<Arc<Cancelled>>,
    /// Bottom layer first.
    pub layers: Arc<Vec<HostLayer>>,
}

impl Host {
    pub(crate) fn report(&self, fraction: f32) {
        if let Some(progress) = &self.progress {
            progress(fraction.clamp(0.0, 1.0));
        }
    }
    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancelled.as_ref().is_some_and(|c| c())
    }
}

/// A band's share of the run, for its progress calls: `(first, length)` of `0.0..=1.0`.
pub(crate) type Share = (f32, f32);

type Ctx<'a> = Caller<'a, HostStore>;

fn memory(c: &Ctx<'_>) -> Option<Memory> {
    c.get_export("memory").and_then(wasmi::Extern::into_memory)
}

fn write(c: &mut Ctx<'_>, at: i32, bytes: &[u8]) -> Option<()> {
    let at = at as u32 as usize;
    let memory = memory(c)?;
    memory.data_mut(&mut *c).get_mut(at..at.checked_add(bytes.len())?)?.copy_from_slice(bytes);
    Some(())
}

fn layer(c: &Ctx<'_>, index: i32) -> Option<HostLayer> {
    c.data().host.layers.get(usize::try_from(index).ok()?).cloned()
}

fn layer_name(c: &mut Ctx<'_>, index: i32, at: i32, room: i32) -> Option<i32> {
    let name = layer(c, index)?.name;
    let bytes = name.as_bytes();
    write(c, at, bytes.get(..bytes.len().min(usize::try_from(room).ok()?))?)?;
    i32::try_from(bytes.len()).ok()
}

fn layer_info(c: &mut Ctx<'_>, index: i32, at: i32) -> Option<i32> {
    let l = layer(c, index)?;
    let b = l.surface.content_bounds();
    let flags = i32::from(l.visible) | i32::from(l.target) << 1;
    let words = [b.x0, b.y0, b.x1, b.y1, l.surface.channels() as i32, flags].map(i32::to_le_bytes);
    let mut out = words.concat();
    out.extend_from_slice(&l.opacity.to_le_bytes());
    write(c, at, &out)?;
    Some(0)
}

fn layer_read(c: &mut Ctx<'_>, index: i32, [x, y, w, h]: [i32; 4], at: i32, len: i32) -> Option<i32> {
    let l = layer(c, index)?;
    let (width, height) = (usize::try_from(w).ok()?, usize::try_from(h).ok()?);
    let bytes = width.checked_mul(height)?.checked_mul(l.surface.channels())?.checked_mul(4)?;
    let (start, len) = (at as u32 as usize, usize::try_from(len).ok()?);
    let memory = memory(c)?;
    // Refused before anything is read: the block must lie in the module's own memory.
    if bytes > len || start.checked_add(bytes)? > memory.data(&*c).len() {
        return None;
    }
    // One row at a time, so the host never holds a second copy of a large block.
    let row = width * l.surface.channels() * 4;
    for i in 0..h {
        let top = y.checked_add(i)?;
        let samples = l.surface.read_region(Rect::new(x, top, x.checked_add(w)?, top.checked_add(1)?));
        let from = start + i as usize * row;
        let to = memory.data_mut(&mut *c).get_mut(from..from + row)?;
        for (d, v) in to.as_chunks_mut::<4>().0.iter_mut().zip(&samples) {
            *d = v.to_le_bytes();
        }
    }
    Some(0)
}

/// The deadline and a cancel hold inside host calls too: their work costs the module no fuel.
fn check(c: &Ctx<'_>) -> Result<(), wasmi::Error> {
    c.data().deadline.check().map_err(|e| wasmi::Error::new(e.to_string()))
}

pub(crate) fn link(linker: &mut Linker<HostStore>) -> Result<(), wasmi::errors::LinkerError> {
    linker.func_wrap(MODULE, "progress", |c: Ctx<'_>, done: f32| -> i32 {
        let state = c.data();
        if done.is_finite() {
            state.host.report(state.share.0 + state.share.1 * done.clamp(0.0, 1.0));
        }
        i32::from(state.host.is_cancelled())
    })?;
    linker.func_wrap(MODULE, "layer_count", |c: Ctx<'_>| -> i32 { i32::try_from(c.data().host.layers.len()).unwrap_or(i32::MAX) })?;
    linker.func_wrap(MODULE, "layer_name", |mut c: Ctx<'_>, index: i32, at: i32, room: i32| -> Result<i32, wasmi::Error> {
        check(&c)?;
        Ok(layer_name(&mut c, index, at, room).unwrap_or(-1))
    })?;
    linker.func_wrap(MODULE, "layer_info", |mut c: Ctx<'_>, index: i32, at: i32| -> Result<i32, wasmi::Error> {
        check(&c)?;
        Ok(layer_info(&mut c, index, at).unwrap_or(-1))
    })?;
    linker.func_wrap(MODULE, "layer_read", |mut c: Ctx<'_>, index: i32, x: i32, y: i32, w: i32, h: i32, at: i32, len: i32| -> Result<i32, wasmi::Error> {
        check(&c)?;
        Ok(layer_read(&mut c, index, [x, y, w, h], at, len).unwrap_or(-1))
    })?;
    Ok(())
}
