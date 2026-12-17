//! Translated shaders kept on disk (decision 0003): under the configured
//! cache folder, keyed by the container's content, by the translator

use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use mivc_pipeline::{Cache, Converter};
use mivc_shader::emit::{HostShader, StaticSampler, UserData};
use mivc_shader::resource::RootIndexedView;
use mivc_shader::{HwStage, RootType};

static CACHE: OnceLock<Cache> = OnceLock::new();
static HITS: AtomicU64 = AtomicU64::new(0);
static MISSES: AtomicU64 = AtomicU64::new(0);

/// Keeps translated shaders in `dir` from now on.
pub fn use_shader_cache(dir: PathBuf) {
    match Cache::open(dir) {
        Ok(cache) => {
            let _ = CACHE.set(cache);
        }
        Err(e) => tracing::warn!(error = %e, "shader cache: cannot be opened, every shader is translated afresh"),
    }
}

/// Shaders found in the cache and translated since the start.
pub(crate) fn counts() -> (u64, u64) {
    (HITS.load(Ordering::Relaxed), MISSES.load(Ordering::Relaxed))
}

/// What identifies this translator: the BLAKE3 of its sources
/// (`mivc_shader::sources`: the rules by hash are not among them, each
fn build() -> &'static [u8; 32] {
    static BUILD: OnceLock<[u8; 32]> = OnceLock::new();
    BUILD.get_or_init(|| {
        // --- Device first: the key reads host defaults (wave size, vendor, PS waterfall) ---
        // Before this, only `probe_view_limit` (below) made the device, so the ordering held indirectly.
        let _ = crate::host::host();
        let limit = mivc_shader::emit::loop_limit();
        if limit != mivc_shader::emit::DEFAULT_LOOP_LIMIT {
            tracing::info!(
                limit,
                "MIVC_SHADER_LOOP_LIMIT: translated loops stop sooner"
            );
        }
        let mut hash = blake3::Hasher::new();
        for source in mivc_shader::sources().iter().copied().chain([include_str!("shader_cache.rs")]) {
            hash.update(&(source.len() as u64).to_le_bytes());
            hash.update(source.as_bytes());
        }
        hash.update(env!("CARGO_PKG_VERSION").as_bytes());
        hash.update(&limit.to_le_bytes());
        // So are the view heap's null slot (it differs by host GPU) and the
        // null slot that ends the title's slots there (it follows from the
        crate::descriptor::host::probe_view_limit();
        hash.update(&mivc_shader::emit::view_heap_limit().to_le_bytes());
        hash.update(&mivc_shader::emit::view_title_limit().to_le_bytes());
        // And whether the host runs waves of 32 (wave64 programs are made
        // for them then): known once the host is made, as it is now.
        hash.update(&[u8::from(mivc_shader::emit::host_uses_wave32())]);
        // And whether the host is NVIDIA's, whose graphics stages read user
        // data at rows the driver cannot know (`mivc_shader::emit::USER_ZERO`).
        hash.update(&[u8::from(mivc_shader::emit::host_nvidia())]);
        hash.update(&[u8::from(mivc_shader::emit::host_is_amd())]);
        // And whether pixel shaders keep the console's own waterfall loops (Windows AMD RDNA 1),
        // separating enabled vs. disabled translations within the same build (even when
        if mivc_shader::emit::ps_keep_waterfall_enabled() {
            hash.update(b"ps_keep_waterfall");
        }
        // And whether the BVH builder's atomics are fenced (on by default on
        // AMD; `MIVC_BVH_FENCES` is not one of the `MIVC_` names below).
        hash.update(&[u8::from(mivc_shader::emit::bvh_fences_enabled())]);
        // And whether heap indices are read as one value for the wave (on by
        // default on AMD; `MIVC_HEAP_FIRST_LANE` overrides).
        hash.update(&[u8::from(mivc_shader::emit::heap_first_lane())]);
        // And whether pixel programs get their live-quad test (`MIVC_QUAD_LIVE`).
        hash.update(&[u8::from(mivc_shader::emit::quad_live_on())]);
        // And the programs whose heap indices are marked non-uniform (by host and
        // `MIVC_HEAP_NONUNIFORM`).
        for program in mivc_shader::emit::heap_nonuniform_programs() {
            hash.update(&program.to_le_bytes());
        }
        // So are the switches a translation reads: without them here a
        // run with a translator switch set is served the translations an
        // earlier run of the same executable cached with the switch unset.
        for name in mivc_shader::SWITCHES {
            hash.update(name.as_bytes());
            hash.update(b"=");
            if let Some(value) = mivc_core::env_os(name) {
                hash.update(value.as_encoded_bytes());
            }
            hash.update(&[0]);
        }
        // And which clean-up passes ran over the translated code.
        hash.update(&mivc_shader::emit::shader_opt().to_le_bytes());
        *hash.finalize().as_bytes()
    })
}

/// Shaders found in the cache and translated since the start, for offline preparation.
pub fn cache_counts() -> (u64, u64) {
    counts()
}

/// The translator's cache identity as hex: a scan index made under another one is stale.
pub fn cache_key_hex() -> String {
    blake3::Hash::from_bytes(*build()).to_hex().to_string()
}

/// The translation of `container`, through the disk cache.
pub fn translated(container: &[u8]) -> Result<HostShader, String> {
    host_shader(container)
}

/// Translates `container` into the disk shader cache if not already present.
pub fn warm_shader(container: &[u8]) -> Result<bool, String> {
    let misses_before = MISSES.load(Ordering::Relaxed);
    host_shader(container)?;
    Ok(MISSES.load(Ordering::Relaxed) > misses_before)
}

/// The translation of a console shader container, from the cache when
/// there is one.
pub(crate) fn host_shader(container: &[u8]) -> Result<HostShader, String> {
    let translate = |c: &[u8]| mivc_shader::emit::translate(c).map_err(|e| e.to_string());
    translation(container, "shader.dxil", translate)
}

/// The quad mask variant of a pixel program's translation
/// (`mivc_shader::emit::translate_quad_masked`), from the cache when there
/// is one: an entry of its own, beside the program's translation.
pub(crate) fn host_shader_quad_masked(container: &[u8]) -> Result<HostShader, String> {
    let translate = |c: &[u8]| mivc_shader::emit::translate_quad_masked(c).map_err(|e| e.to_string());
    translation(container, "shader-quad-mask.dxil", translate)
}

// --- Offline pipelines (technique adapted from vodka, skuza-oss/vodka, GPL-3.0-or-later) ---
/// The gameplay adapter as an offline pipeline host, so warmed driver caches match play.
pub fn offline_host() -> Result<mivc_shader::emit::host::Host, String> {
    let host = crate::host::host().ok_or("no host device for offline pipelines")?;
    Ok(mivc_shader::emit::host::Host { device: host.device.clone() })
}

/// One host pipeline for `shader` with a stub partner, made through the pipeline blob store
/// so it persists. `Ok(true)`: created from an earlier run's blob, no driver compile.
pub fn offline_pipeline(
    host: &mivc_shader::emit::host::Host,
    shader: &HostShader,
    stub_ps: &HostShader,
) -> Result<bool, String> {
    use windows::Win32::Graphics::Direct3D12::*;
    let fail = |e: String| windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e);
    let stub_vs;
    let (kind, first, second) = match shader.stage {
        HwStage::Cs => ("compute", shader, shader),
        HwStage::Vs => ("graphics", shader, stub_ps),
        HwStage::Ms => ("mesh", shader, stub_ps),
        _ => {
            stub_vs = mivc_shader::emit::host::stub_vs(shader)?;
            ("graphics", &stub_vs, shader)
        }
    };
    let root = match shader.stage {
        HwStage::Cs => host.root_signature_for(&[(shader, D3D12_SHADER_VISIBILITY_ALL)])?,
        HwStage::Ms => host.root_signature_for(&[
            (first, D3D12_SHADER_VISIBILITY_MESH),
            (second, D3D12_SHADER_VISIBILITY_PIXEL),
        ])?,
        _ => host.root_signature(first, second)?,
    };
    let mut h = blake3::Hasher::new();
    for part in [b"offline".as_slice(), kind.as_bytes(), &first.dxil, &second.dxil, build()] {
        h.update(&(part.len() as u64).to_le_bytes());
        h.update(part);
    }
    let name = h.finalize().to_hex()[..32].to_owned();
    let loaded = std::cell::Cell::new(false);
    crate::pipeline::offline_blob(&name, kind, |cached| {
        let made = match shader.stage {
            HwStage::Cs => host.compute_pipeline_cached(&root, &shader.dxil, cached),
            HwStage::Ms => host
                .mesh_pipeline_cached(&root, &first.dxil, &second.dxil, cached)
                .map_err(fail)?,
            _ => host.pipeline_cached(&root, &first.dxil, &second.dxil, cached).map_err(fail)?,
        };
        loaded.set(cached.is_some() && made.is_ok());
        made
    })
    .map_err(|e| e.message().to_string())?;
    Ok(loaded.get())
}

/// Waits up to `limit` for queued pipeline blobs to reach the disk; returns those left.
pub fn flush_offline_pipelines(limit: std::time::Duration) -> u64 {
    let began = std::time::Instant::now();
    while crate::pipeline::offline_blobs_queued() > 0 && began.elapsed() < limit {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    crate::pipeline::offline_blobs_queued()
}

fn translation(
    container: &[u8],
    id: &'static str,
    translate: impl Fn(&[u8]) -> Result<HostShader, String> + Send + Sync,
) -> Result<HostShader, String> {
    match CACHE.get() {
        Some(cache) => cached(
            cache,
            id,
            build(),
            mivc_shader::emit::host_uses_wave32(),
            mivc_shader::emit::differs_by_diagnostics(container),
            &mivc_shader::emit::rules_for(container),
            container,
            translate,
        ),
        None => translate(container),
    }
}

/// The cache entry's converter: the build, host wave mode, diagnostics mark,
/// rules and container in ([`KEYED`] bytes before the container), the encoded
/// translation out. `ran` tells a miss from a hit.
struct Translate<F> {
    /// The converter's name: the translation or its quad mask variant.
    id: &'static str,
    translate: F,
    ran: AtomicBool,
}

impl<F: Fn(&[u8]) -> Result<HostShader, String> + Send + Sync> Converter for Translate<F> {
    fn id(&self) -> &'static str {
        self.id
    }
    fn version(&self) -> u32 {
        // Version 1 did not distinguish translations made for 32-lane hosts.
        2
    }
    fn convert(&self, input: &[u8]) -> anyhow::Result<Vec<u8>> {
        self.ran.store(true, Ordering::Relaxed);
        let shader = (self.translate)(&input[KEYED..]).map_err(anyhow::Error::msg)?;
        let _zone = mivc_tracy::zone!("shader cache: encode");
        Ok(encode(&shader))
    }
}

/// The key's bytes before the container: the build, the host wave mode, the
/// diagnostics mark and the rules.
const KEYED: usize = 32 + 1 + 1 + 32;

/// `diagnostics`: whether this build's translation of the container is one a
/// build without the diagnostics feature does not make
fn cached(
    cache: &Cache,
    id: &'static str,
    build: &[u8; 32],
    wave32: bool,
    diagnostics: bool,
    rules: &[u8; 32],
    container: &[u8],
    translate: impl Fn(&[u8]) -> Result<HostShader, String> + Send + Sync,
) -> Result<HostShader, String> {
    thread_local! {
        static INPUT_SCRATCH: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let converter = Translate {
        id,
        translate,
        ran: AtomicBool::new(false),
    };
    let read_result = INPUT_SCRATCH.with_borrow_mut(|input| -> Result<Option<HostShader>, String> {
        input.clear();
        input.reserve(KEYED + container.len());
        input.extend_from_slice(build);
        input.push(u8::from(wave32));
        input.push(u8::from(diagnostics));
        input.extend_from_slice(rules);
        input.extend_from_slice(container);
        debug_assert_eq!(input.len(), KEYED + container.len());
        for _ in 0..2 {
            let path = cache
                .get_or_convert(&converter, input)
                .map_err(|e| format!("{e:#}"))?;
            let read = {
                let _zone = mivc_tracy::zone!("shader cache: read");
                std::fs::read(&path).ok().and_then(|b| decode(&b))
            };
            if let Some(shader) = read {
                let (counter, what) = if converter.ran.load(Ordering::Relaxed) {
                    (&MISSES, "translated and cached")
                } else {
                    (&HITS, "from the cache")
                };
                counter.fetch_add(1, Ordering::Relaxed);
                tracing::trace!(path = %path.display(), "shader cache: {what}");
                return Ok(Some(shader));
            }
            tracing::debug!(path = %path.display(), "shader cache: entry unreadable, translated again");
            let _ = std::fs::remove_file(&path);
        }
        // Keep TLS buffer bounded so giant outlier shaders do not stay pinned.
        if input.capacity() > (2 << 20) {
            input.clear();
            input.shrink_to_fit();
        }
        Ok(None)
    })?;
    if let Some(shader) = read_result {
        return Ok(shader);
    }
    MISSES.fetch_add(1, Ordering::Relaxed);
    (converter.translate)(container)
}

const MAGIC: &[u8; 4] = b"VSH1";
const STAGES: [HwStage; 8] = [
    HwStage::Ls,
    HwStage::Hs,
    HwStage::Es,
    HwStage::Gs,
    HwStage::Vs,
    HwStage::Ps,
    HwStage::Ms,
    HwStage::Cs,
];

fn root_code(r: RootType) -> u32 {
    match r {
        RootType::Constants => 0,
        RootType::Descriptor => 1,
        RootType::Table => 2,
        RootType::ImmediateSampler => 3,
        RootType::ResourceHeap => 4,
        RootType::SamplerHeap => 5,
        RootType::Other(x) => 6 + x,
    }
}

fn root_type(code: u32) -> RootType {
    match code {
        0 => RootType::Constants,
        1 => RootType::Descriptor,
        2 => RootType::Table,
        3 => RootType::ImmediateSampler,
        4 => RootType::ResourceHeap,
        5 => RootType::SamplerHeap,
        x => RootType::Other(x - 6),
    }
}

/// Little-endian words and length-prefixed lists.
fn encode(s: &HostShader) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    let word = |out: &mut Vec<u8>, v: u32| out.extend(v.to_le_bytes());
    let stage = STAGES.iter().position(|&x| x == s.stage).unwrap_or(0) as u32;
    word(&mut out, stage);
    word(&mut out, s.dxil.len() as u32);
    out.extend(&s.dxil);
    word(&mut out, s.user_data.len() as u32);
    for u in &s.user_data {
        for v in [u.index, u32::from(u.slot), root_code(u.root), u.dword] {
            word(&mut out, v);
        }
    }
    word(&mut out, s.samplers.len() as u32);
    for sampler in &s.samplers {
        for &v in sampler {
            word(&mut out, v);
        }
    }
    word(&mut out, s.static_samplers.len() as u32);
    for t in &s.static_samplers {
        let [u, v, w] = t.address;
        let words = [
            t.filter,
            u,
            v,
            w,
            t.mip_lod_bias.to_bits(),
            t.max_anisotropy,
            t.comparison,
            t.border,
            t.min_lod.to_bits(),
            t.max_lod.to_bits(),
        ];
        for v in words {
            word(&mut out, v);
        }
    }
    for slots in [&s.root_cbvs, &s.root_srvs, &s.root_uavs] {
        word(&mut out, slots.len() as u32);
        out.extend(slots);
    }
    word(&mut out, s.root_indexed_views.len() as u32);
    for view in &s.root_indexed_views {
        for value in [
            u32::from(view.table_slot),
            u32::from(view.constant_slot),
            view.constant_dword,
            view.byte_offset,
            u32::from(view.shift),
        ] {
            word(&mut out, value);
        }
    }
    word(&mut out, s.half_views.len() as u32);
    for &(slot, dword) in &s.half_views {
        word(&mut out, u32::from(slot));
        word(&mut out, dword);
    }
    word(&mut out, s.half_accesses);
    for n in s.lds_meetings {
        word(&mut out, n);
    }
    word(&mut out, s.constant_reads.len() as u32);
    for &(slot, dword, end, computed) in &s.constant_reads {
        for value in [u32::from(slot), dword, end, computed] {
            word(&mut out, value);
        }
    }
    word(&mut out, s.slot_views.len() as u32);
    for &(slot, entry) in &s.slot_views {
        word(&mut out, u32::from(slot));
        word(&mut out, entry);
    }
    out
}

fn decode(bytes: &[u8]) -> Option<HostShader> {
    struct Reader<'a>(&'a [u8]);
    impl<'a> Reader<'a> {
        fn take(&mut self, n: usize) -> Option<&'a [u8]> {
            let (head, rest) = self.0.split_at_checked(n)?;
            self.0 = rest;
            Some(head)
        }
        fn word(&mut self) -> Option<u32> {
            Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
        }
        fn list(&mut self) -> Option<Vec<u8>> {
            let n = self.word()? as usize;
            Some(self.take(n)?.to_vec())
        }
    }
    let mut r = Reader(bytes);
    if r.take(4)? != MAGIC {
        return None;
    }
    let stage = *STAGES.get(r.word()? as usize)?;
    let dxil = r.list()?;
    let n = r.word()? as usize;
    let mut user_data = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        user_data.push(UserData {
            index: r.word()?,
            slot: u8::try_from(r.word()?).ok()?,
            root: root_type(r.word()?),
            dword: r.word()?,
        });
    }
    let n = r.word()? as usize;
    let mut samplers = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        samplers.push([r.word()?, r.word()?, r.word()?, r.word()?]);
    }
    let n = r.word()? as usize;
    let mut static_samplers = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        static_samplers.push(StaticSampler {
            filter: r.word()?,
            address: [r.word()?, r.word()?, r.word()?],
            mip_lod_bias: f32::from_bits(r.word()?),
            max_anisotropy: r.word()?,
            comparison: r.word()?,
            border: r.word()?,
            min_lod: f32::from_bits(r.word()?),
            max_lod: f32::from_bits(r.word()?),
        });
    }
    let root_cbvs = r.list()?;
    let root_srvs = r.list()?;
    let root_uavs = r.list()?;
    let n = r.word()? as usize;
    let mut root_indexed_views = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        root_indexed_views.push(RootIndexedView {
            table_slot: u8::try_from(r.word()?).ok()?,
            constant_slot: u8::try_from(r.word()?).ok()?,
            constant_dword: r.word()?,
            byte_offset: r.word()?,
            shift: u8::try_from(r.word()?).ok().filter(|&s| s < 32)?,
        });
    }
    let n = r.word()? as usize;
    let mut half_views = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        half_views.push((u8::try_from(r.word()?).ok()?, r.word()?));
    }
    let half_accesses = r.word()?;
    let lds_meetings = [r.word()?, r.word()?];
    let n = r.word()? as usize;
    let mut constant_reads = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        constant_reads.push((u8::try_from(r.word()?).ok()?, r.word()?, r.word()?, r.word()?));
    }
    let n = r.word()? as usize;
    let mut slot_views = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        slot_views.push((u8::try_from(r.word()?).ok()?, r.word()?));
    }
    r.0.is_empty().then_some(HostShader {
        stage,
        dxil,
        user_data,
        samplers,
        static_samplers,
        root_cbvs,
        root_srvs,
        root_uavs,
        root_indexed_views,
        half_views,
        half_accesses,
        lds_meetings,
        constant_reads,
        slot_views,
    })
}

#[cfg(test)]
#[path = "../../mivc-shader/tests/page_boundaries/dispatch.rs"]
mod page_boundary;

#[cfg(test)]
#[test]
#[ignore = "requires D3D12 with shader model 6.6"]
fn page_boundary_shader_cache_replays_dispatch() {
    use mivc_shader::emit::{self, host::Host};

    let host = Host::new().expect("D3D12 host");
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("mivc-shader-boundary-{}-{unique}", std::process::id()));
    let cache = Cache::open(&dir).expect("create empty shader cache");
    let lookup = |cache: &Cache, container: &[u8], translate: fn(&[u8]) -> Result<HostShader, String>| {
        let build = build();
        cached(
            cache,
            "shader.dxil",
            build,
            emit::host_uses_wave32(),
            emit::differs_by_diagnostics(container),
            &emit::rules_for(container),
            container,
            translate,
        )
        .expect("load shader translation")
    };

    let before = counts();
    page_boundary::resident_boundary_load(&host, |container| {
        lookup(&cache, container, |bytes| emit::translate(bytes).map_err(|e| e.to_string()))
    });
    assert_eq!(counts(), (before.0, before.1 + 1), "cold dispatch must translate");

    let cache = Cache::open(&dir).expect("reopen populated shader cache");
    page_boundary::resident_boundary_load(&host, |container| {
        lookup(&cache, container, |_| panic!("disk cache did not serve the translation"))
    });
    assert_eq!(counts(), (before.0 + 1, before.1 + 1), "warm dispatch must load from disk");
    std::fs::remove_dir_all(dir).expect("remove test shader cache");
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    fn sample_shader(dxil_len: usize) -> HostShader {
        HostShader {
            stage: HwStage::Ps,
            dxil: vec![0xAB; dxil_len],
            user_data: Vec::new(),
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: Vec::new(),
            root_srvs: Vec::new(),
            root_uavs: Vec::new(),
            root_indexed_views: Vec::new(),
            half_views: Vec::new(),
            half_accesses: 0,
            lds_meetings: [0; 2],
            constant_reads: Vec::new(),
            slot_views: Vec::new(),
        }
    }

    #[test]
    fn cached_translate_reuses_tls_input_buffer_across_sizes() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("mivc-shader-cache-tls-{}-{unique}", std::process::id()));
        let cache = Cache::open(&dir).expect("create temp shader cache");
        let build = [7u8; 32];
        let rules = [9u8; 32];
        let first_payload = vec![1u8; 64];
        let second_payload = vec![2u8; 256];

        let a = cached(&cache, "ps", &build, false, false, &rules, &first_payload, |_| {
            Ok(sample_shader(16))
        })
        .expect("cold translate first");
        assert_eq!(a.dxil.len(), 16);

        let a_warm = cached(&cache, "ps", &build, false, false, &rules, &first_payload, |_| {
            panic!("expected cache hit on first payload");
        })
        .expect("warm hit first");
        assert_eq!(a_warm.dxil, a.dxil);

        let b = cached(&cache, "ps", &build, false, false, &rules, &second_payload, |_| {
            Ok(sample_shader(32))
        })
        .expect("cold translate second");
        assert_eq!(b.dxil.len(), 32);

        let _ = std::fs::remove_dir_all(dir);
    }
}
