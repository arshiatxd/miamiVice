//! Separate storage profiles for SSD and HDD pipelines.

pub const FILE_FLAG_SEQUENTIAL_SCAN: u32 = 0x0800_0000;
pub const FILE_FLAG_RANDOM_ACCESS: u32 = 0x1000_0000;

/// Active drive class driving DirectStorage scheduling, flags, and worker pools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageClass {
    Ssd,
    Hdd,
}

impl StorageClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ssd => "ssd",
            Self::Hdd => "hdd",
        }
    }
}

/// Complete scheduling and memory profile derived from [`StorageClass`] and hardware specs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StorageProfile {
    pub class: StorageClass,
    pub staging_floor_bytes: u64,
    pub streaming_workers: usize,
    pub burst_workers: usize,
    pub burst_threshold: usize,
    pub disk_concurrency: usize,
    pub play_merge_max_span: u64,
    pub seq_play_window_bytes: usize,
    pub seq_forward_gap: u64,
    pub open_flags: u32,
    pub hol_bypass_max: usize,
    pub starvation_guard: bool,
    pub cache_hit_bypasses_hdd_throttle: bool,
}

/// Physical-RAM worker tiers matching `mivc_gpu::pipeline::make::memory_cap`.
pub fn memory_cap(ram_gib: Option<u64>) -> usize {
    match ram_gib {
        Some(gb) if gb <= 16 => 4,
        Some(gb) if gb <= 24 => 6,
        Some(gb) if gb <= 32 => 12,
        Some(gb) if gb <= 64 => 16,
        Some(_) => 24,
        None => 8,
    }
}

/// Dynamic SSD staging floor scaling with installed RAM.
pub fn ssd_staging_floor(ram_gib: Option<u64>) -> u64 {
    match ram_gib {
        Some(gb) if gb >= 48 => 96 << 20,
        Some(gb) if gb >= 24 => 64 << 20,
        _ => 32 << 20,
    }
}

/// Extra burst workers allowed when the submission queue backs up.
pub fn burst_workers_for(ram_gib: Option<u64>, parallelism: usize, base: usize) -> usize {
    let headroom = parallelism.saturating_sub(base);
    if ram_gib.is_some_and(|gb| gb <= 16) {
        headroom.min(2)
    } else {
        headroom.min(4)
    }
}

impl StorageProfile {
    /// Parallel streaming profile for NVMe/SATA SSD volumes.
    pub fn for_ssd(ram_gib: Option<u64>, parallelism: usize) -> Self {
        let base = parallelism.max(1).min(memory_cap(ram_gib));
        let burst = burst_workers_for(ram_gib, parallelism, base);
        Self {
            class: StorageClass::Ssd,
            staging_floor_bytes: ssd_staging_floor(ram_gib),
            streaming_workers: base,
            burst_workers: burst,
            burst_threshold: 16,
            disk_concurrency: base + burst,
            play_merge_max_span: 0,
            seq_play_window_bytes: 0,
            seq_forward_gap: 0,
            open_flags: FILE_FLAG_RANDOM_ACCESS,
            hol_bypass_max: 4,
            starvation_guard: true,
            cache_hit_bypasses_hdd_throttle: false,
        }
    }

    /// Overhauled HDD profile: decouples low disk seek concurrency from CPU decode workers.
    pub fn for_hdd(
        ram_gib: Option<u64>,
        parallelism: usize,
        slow_rpm: bool,
        disk_override: Option<usize>,
    ) -> Self {
        let primary = parallelism.max(1).min(memory_cap(ram_gib));
        let decode_workers = primary.max(3).min(parallelism.max(3));
        let burst = burst_workers_for(ram_gib, parallelism, decode_workers).min(2);
        let disk_concurrency = disk_override
            .map(|n| n.clamp(1, 8))
            .unwrap_or(if slow_rpm { 1 } else { 3 });
        Self {
            class: StorageClass::Hdd,
            staging_floor_bytes: 64 << 20,
            streaming_workers: decode_workers,
            burst_workers: burst,
            burst_threshold: 8,
            disk_concurrency,
            play_merge_max_span: 2 << 20,
            seq_play_window_bytes: 2 << 20,
            seq_forward_gap: 128 << 10,
            open_flags: 0,
            hol_bypass_max: 4,
            starvation_guard: true,
            cache_hit_bypasses_hdd_throttle: true,
        }
    }
}

/// Parses `MIVC_STORAGE_CLASS` (`ssd`/`nvme`/`sata` vs `hdd`/`rotational`).
pub fn parse_storage_class(raw: Option<&str>) -> Option<StorageClass> {
    let trimmed = raw?.trim().to_ascii_lowercase();
    match trimmed.as_str() {
        "ssd" | "nvme" | "sata" | "sata-ssd" | "nvme-ssd" => Some(StorageClass::Ssd),
        "hdd" | "hdd7200" | "hdd5400" | "rotational" | "hybrid" => Some(StorageClass::Hdd),
        _ => None,
    }
}

/// Resolves active storage class: explicit class override, then HDD mode override, then seek probe.
pub fn effective_class(
    class_override: Option<StorageClass>,
    hdd_override: Option<bool>,
    rotational_seen: bool,
) -> StorageClass {
    if let Some(cls) = class_override {
        return cls;
    }
    match hdd_override {
        Some(true) => StorageClass::Hdd,
        Some(false) => StorageClass::Ssd,
        None if rotational_seen => StorageClass::Hdd,
        None => StorageClass::Ssd,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssd_profile_scales_staging_and_workers_with_ram() {
        let p16 = StorageProfile::for_ssd(Some(16), 12);
        assert_eq!(p16.class, StorageClass::Ssd);
        assert_eq!(p16.staging_floor_bytes, 32 << 20);
        assert_eq!(p16.streaming_workers, 4);
        assert_eq!(p16.open_flags, FILE_FLAG_RANDOM_ACCESS);
        assert_eq!(p16.play_merge_max_span, 0);

        let p32 = StorageProfile::for_ssd(Some(32), 16);
        assert_eq!(p32.staging_floor_bytes, 64 << 20);
        assert_eq!(p32.streaming_workers, 12);

        let p64 = StorageProfile::for_ssd(Some(64), 24);
        assert_eq!(p64.staging_floor_bytes, 96 << 20);
        assert_eq!(p64.streaming_workers, 16);
        assert!(p64.burst_workers > 0);
    }

    #[test]
    fn hdd_profile_decouples_disk_concurrency_from_cpu_decode_workers() {
        let h72 = StorageProfile::for_hdd(Some(16), 12, false, None);
        assert_eq!(h72.class, StorageClass::Hdd);
        assert_eq!(h72.disk_concurrency, 3);
        assert!(h72.streaming_workers >= 4);
        assert_eq!(h72.staging_floor_bytes, 64 << 20);
        assert_eq!(h72.play_merge_max_span, 2 << 20);
        assert_eq!(h72.seq_play_window_bytes, 2 << 20);
        assert_eq!(h72.seq_forward_gap, 128 << 10);
        assert!(h72.cache_hit_bypasses_hdd_throttle);

        let h54 = StorageProfile::for_hdd(Some(16), 12, true, None);
        assert_eq!(h54.disk_concurrency, 1);
        assert!(h54.streaming_workers >= 4);

        let hov = StorageProfile::for_hdd(Some(16), 12, false, Some(3));
        assert_eq!(hov.disk_concurrency, 3);
    }

    #[test]
    fn parse_and_precedence_select_expected_class() {
        assert_eq!(parse_storage_class(Some("ssd")), Some(StorageClass::Ssd));
        assert_eq!(parse_storage_class(Some("NVMe-SSD")), Some(StorageClass::Ssd));
        assert_eq!(parse_storage_class(Some("hdd")), Some(StorageClass::Hdd));
        assert_eq!(parse_storage_class(Some("hdd5400")), Some(StorageClass::Hdd));
        assert_eq!(parse_storage_class(Some("auto")), None);

        assert_eq!(effective_class(Some(StorageClass::Ssd), Some(true), true), StorageClass::Ssd);
        assert_eq!(effective_class(None, Some(true), false), StorageClass::Hdd);
        assert_eq!(effective_class(None, Some(false), true), StorageClass::Ssd);
        assert_eq!(effective_class(None, None, true), StorageClass::Hdd);
        assert_eq!(effective_class(None, None, false), StorageClass::Ssd);
    }
}
