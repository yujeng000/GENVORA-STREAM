//! Monitoring resource mesin lokal (v0.14.0), hanya baca dan hanya agregat.
//!
//! Sumber Linux: `/proc/stat`, `/proc/meminfo`, `/proc/net/dev`,
//! `/proc/<pid>/stat|status` untuk PID modul milik supervisor GenVora,
//! `statvfs` folder storage, dan sysfs amdgpu bila terbaca. Setiap metrik
//! yang tidak terbaca adalah `null` ("tidak tersedia" di UI) — tidak pernah
//! diisi 0 atau angka contoh. Persen CPU, laju network, dan CPU per modul
//! butuh dua sampel; sampel pertama mengembalikan `null` untuk ketiganya.
//! Tidak ada daftar/nama proses asing dan tidak ada path pribadi di respons.

use serde::Serialize;
use std::{
    collections::HashMap,
    path::Path,
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Respons yang sama disajikan ulang dalam jendela ini agar polling UI
/// tidak membaca /proc berkali-kali per detik.
const CACHE_TTL: Duration = Duration::from_millis(1_500);

#[derive(Clone, Debug, Serialize)]
pub struct CpuResources {
    /// Persen sibuk seluruh inti sejak sampel sebelumnya; null pada sampel pertama.
    pub percent: Option<f64>,
    pub logical_cores: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct MemoryResources {
    pub total_bytes: Option<u64>,
    pub used_bytes: Option<u64>,
    pub available_bytes: Option<u64>,
    pub percent: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct GpuResources {
    pub percent: Option<f64>,
    pub temperature_c: Option<f64>,
    pub vram_used_bytes: Option<u64>,
    pub vram_total_bytes: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DiskResources {
    pub total_bytes: Option<u64>,
    pub used_bytes: Option<u64>,
    pub available_bytes: Option<u64>,
    pub percent: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct NetworkResources {
    /// Byte/detik seluruh antarmuka non-loopback sejak sampel sebelumnya.
    pub rx_bytes_per_sec: Option<f64>,
    pub tx_bytes_per_sec: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ModuleResources {
    pub id: String,
    pub pid: Option<u32>,
    /// Persen satu inti (dapat >100 untuk proses multi-thread); null bila
    /// belum ada dua sampel untuk PID + waktu mulai yang sama.
    pub cpu_percent: Option<f64>,
    pub memory_bytes: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SystemResources {
    pub sampled_at: u64,
    /// Jarak ke sampel sebelumnya yang dipakai persen/laju; null sampel pertama.
    pub sample_interval_ms: Option<u64>,
    pub cpu: CpuResources,
    pub memory: MemoryResources,
    pub gpu: GpuResources,
    pub disk: DiskResources,
    pub network: NetworkResources,
    pub modules: Vec<ModuleResources>,
}

#[derive(Clone, Copy)]
struct CpuSample {
    total: u64,
    idle: u64,
}

#[derive(Clone, Copy)]
struct ProcSample {
    ticks: u64,
    start_time: u64,
}

struct Previous {
    at: Instant,
    cpu: Option<CpuSample>,
    net: Option<(u64, u64)>,
    procs: HashMap<u32, ProcSample>,
    pid_set: Vec<(String, Option<u32>)>,
    cached: SystemResources,
}

pub struct ResourceSampler {
    previous: Mutex<Option<Previous>>,
}

impl Default for ResourceSampler {
    fn default() -> Self {
        Self { previous: Mutex::new(None) }
    }
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// Baris `cpu` agregat /proc/stat: (total, idle+iowait) dalam tick.
fn parse_cpu_stat(text: &str) -> Option<CpuSample> {
    let line = text.lines().find(|l| l.starts_with("cpu "))?;
    let fields: Vec<u64> = line[3..].split_whitespace().filter_map(|f| f.parse().ok()).collect();
    if fields.len() < 5 {
        return None;
    }
    // user nice system idle iowait irq softirq steal; guest sudah termasuk user/nice.
    let total: u64 = fields.iter().take(8).sum();
    let idle = fields[3] + fields[4];
    Some(CpuSample { total, idle })
}

fn cpu_percent(prev: CpuSample, cur: CpuSample) -> Option<f64> {
    let total = cur.total.checked_sub(prev.total)?;
    let idle = cur.idle.checked_sub(prev.idle)?;
    if total == 0 || idle > total {
        return None;
    }
    Some(((total - idle) as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
}

fn logical_cores(text: &str) -> Option<u64> {
    let n = text
        .lines()
        .filter(|l| l.starts_with("cpu") && l[3..].chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false))
        .count();
    (n > 0).then_some(n as u64)
}

fn parse_meminfo(text: &str) -> MemoryResources {
    let kib = |key: &str| -> Option<u64> {
        text.lines().find(|l| l.starts_with(key))?.split_whitespace().nth(1)?.parse::<u64>().ok().map(|v| v * 1024)
    };
    let total = kib("MemTotal:");
    let available = kib("MemAvailable:");
    let used = match (total, available) {
        (Some(t), Some(a)) if a <= t => Some(t - a),
        _ => None,
    };
    let percent = match (total, used) {
        (Some(t), Some(u)) if t > 0 => Some(u as f64 / t as f64 * 100.0),
        _ => None,
    };
    MemoryResources { total_bytes: total, used_bytes: used, available_bytes: available, percent }
}

/// Jumlah byte terima/kirim seluruh antarmuka selain loopback.
fn parse_net_dev(text: &str) -> Option<(u64, u64)> {
    let (mut rx, mut tx, mut seen) = (0u64, 0u64, false);
    for line in text.lines().skip(2) {
        let Some((name, rest)) = line.split_once(':') else { continue };
        if name.trim() == "lo" {
            continue;
        }
        let fields: Vec<u64> = rest.split_whitespace().filter_map(|f| f.parse().ok()).collect();
        if fields.len() >= 9 {
            rx = rx.saturating_add(fields[0]);
            tx = tx.saturating_add(fields[8]);
            seen = true;
        }
    }
    seen.then_some((rx, tx))
}

fn rate(prev: u64, cur: u64, secs: f64) -> Option<f64> {
    if secs <= 0.0 {
        return None;
    }
    cur.checked_sub(prev).map(|d| d as f64 / secs)
}

/// (utime+stime tick, starttime) dari /proc/<pid>/stat. Nama proses dalam
/// kurung dapat memuat spasi/kurung, jadi urai sesudah kurung tutup terakhir.
fn parse_proc_stat(text: &str) -> Option<ProcSample> {
    let rest = text.rsplit_once(')')?.1;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // fields[0] = state (kolom 3); utime kolom 14 -> indeks 11, stime 15 -> 12,
    // starttime kolom 22 -> indeks 19.
    let utime: u64 = fields.get(11)?.parse().ok()?;
    let stime: u64 = fields.get(12)?.parse().ok()?;
    let start_time: u64 = fields.get(19)?.parse().ok()?;
    Some(ProcSample { ticks: utime + stime, start_time })
}

fn parse_proc_rss(text: &str) -> Option<u64> {
    text.lines()
        .find(|l| l.starts_with("VmRSS:"))?
        .split_whitespace()
        .nth(1)?
        .parse::<u64>()
        .ok()
        .map(|kib| kib * 1024)
}

#[cfg(unix)]
fn ticks_per_sec() -> f64 {
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if hz > 0 {
        hz as f64
    } else {
        100.0
    }
}
#[cfg(not(unix))]
fn ticks_per_sec() -> f64 {
    100.0
}

#[cfg(unix)]
fn disk_resources(root: &Path) -> DiskResources {
    use std::os::unix::ffi::OsStrExt;
    let Ok(cpath) = std::ffi::CString::new(root.as_os_str().as_bytes()) else {
        return DiskResources { total_bytes: None, used_bytes: None, available_bytes: None, percent: None };
    };
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(cpath.as_ptr(), &mut stat) } != 0 {
        return DiskResources { total_bytes: None, used_bytes: None, available_bytes: None, percent: None };
    }
    let block = if stat.f_frsize > 0 { stat.f_frsize as u64 } else { stat.f_bsize as u64 };
    let total = (stat.f_blocks as u64).saturating_mul(block);
    let available = (stat.f_bavail as u64).saturating_mul(block);
    let free = (stat.f_bfree as u64).saturating_mul(block);
    if total == 0 || free > total {
        return DiskResources { total_bytes: None, used_bytes: None, available_bytes: None, percent: None };
    }
    let used = total - free;
    DiskResources {
        total_bytes: Some(total),
        used_bytes: Some(used),
        available_bytes: Some(available.min(total)),
        percent: Some(used as f64 / total as f64 * 100.0),
    }
}
#[cfg(not(unix))]
fn disk_resources(_root: &Path) -> DiskResources {
    DiskResources { total_bytes: None, used_bytes: None, available_bytes: None, percent: None }
}

fn read_u64(path: &Path) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// GPU dari sysfs amdgpu (Radeon terintegrasi Akbar): kartu pertama yang
/// melaporkan gpu_busy_percent. Tidak terbaca -> semua null, bukan 0.
fn gpu_resources() -> GpuResources {
    let empty = GpuResources { percent: None, temperature_c: None, vram_used_bytes: None, vram_total_bytes: None };
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else { return empty };
    let mut cards: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .map(|n| {
                    let n = n.to_string_lossy();
                    n.starts_with("card") && n[4..].chars().all(|c| c.is_ascii_digit()) && !n[4..].is_empty()
                })
                .unwrap_or(false)
        })
        .collect();
    cards.sort();
    for card in cards {
        let device = card.join("device");
        let Some(busy) = read_u64(&device.join("gpu_busy_percent")) else { continue };
        if busy > 100 {
            continue;
        }
        let temperature_c = std::fs::read_dir(device.join("hwmon"))
            .ok()
            .and_then(|mut rd| rd.find_map(|e| e.ok().map(|e| e.path())))
            .and_then(|hwmon| read_u64(&hwmon.join("temp1_input")))
            .map(|milli| milli as f64 / 1000.0)
            .filter(|t| (-50.0..=200.0).contains(t));
        return GpuResources {
            percent: Some(busy as f64),
            temperature_c,
            vram_used_bytes: read_u64(&device.join("mem_info_vram_used")),
            vram_total_bytes: read_u64(&device.join("mem_info_vram_total")),
        };
    }
    empty
}

impl ResourceSampler {
    /// Sampel baru (atau cache <1,5 detik untuk himpunan PID yang sama).
    /// `modules` hanya PID modul milik supervisor + Core; tidak ada proses lain.
    pub fn sample(&self, storage_root: &Path, modules: &[(String, Option<u32>)]) -> SystemResources {
        let mut guard = self.previous.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        if let Some(prev) = guard.as_ref() {
            if prev.pid_set == modules && now.duration_since(prev.at) < CACHE_TTL {
                return prev.cached.clone();
            }
        }

        let stat_text = read("/proc/stat").unwrap_or_default();
        let cpu_now = parse_cpu_stat(&stat_text);
        let net_now = read("/proc/net/dev").and_then(|t| parse_net_dev(&t));

        let mut proc_now: HashMap<u32, ProcSample> = HashMap::new();
        let mut module_rows = Vec::with_capacity(modules.len());
        for (id, pid) in modules {
            let (sample, memory_bytes) = match pid {
                Some(pid) => {
                    let sample = read(&format!("/proc/{pid}/stat")).and_then(|t| parse_proc_stat(&t));
                    if let Some(s) = sample {
                        proc_now.insert(*pid, s);
                    }
                    let rss = read(&format!("/proc/{pid}/status")).and_then(|t| parse_proc_rss(&t));
                    (sample, rss)
                }
                None => (None, None),
            };
            module_rows.push((id.clone(), *pid, sample, memory_bytes));
        }

        let (interval_ms, cpu_pct, rx_rate, tx_rate) = match guard.as_ref() {
            Some(prev) => {
                let secs = now.duration_since(prev.at).as_secs_f64();
                let cpu_pct = match (prev.cpu, cpu_now) {
                    (Some(p), Some(c)) => cpu_percent(p, c),
                    _ => None,
                };
                let (rx, tx) = match (prev.net, net_now) {
                    (Some((prx, ptx)), Some((crx, ctx))) => (rate(prx, crx, secs), rate(ptx, ctx, secs)),
                    _ => (None, None),
                };
                (Some((secs * 1000.0).round() as u64), cpu_pct, rx, tx)
            }
            None => (None, None, None, None),
        };
        let interval_secs = interval_ms.map(|ms| ms as f64 / 1000.0);
        let hz = ticks_per_sec();

        let modules_out: Vec<ModuleResources> = module_rows
            .into_iter()
            .map(|(id, pid, sample, memory_bytes)| {
                let cpu_percent = match (pid, sample, interval_secs, guard.as_ref()) {
                    (Some(pid), Some(cur), Some(secs), Some(prev)) if secs > 0.0 => prev
                        .procs
                        .get(&pid)
                        .filter(|p| p.start_time == cur.start_time)
                        .and_then(|p| cur.ticks.checked_sub(p.ticks))
                        .map(|delta| delta as f64 / hz / secs * 100.0),
                    _ => None,
                };
                ModuleResources { id, pid, cpu_percent, memory_bytes }
            })
            .collect();

        let resources = SystemResources {
            sampled_at: now_secs(),
            sample_interval_ms: interval_ms,
            cpu: CpuResources { percent: cpu_pct, logical_cores: logical_cores(&stat_text) },
            memory: parse_meminfo(&read("/proc/meminfo").unwrap_or_default()),
            gpu: gpu_resources(),
            disk: disk_resources(storage_root),
            network: NetworkResources { rx_bytes_per_sec: rx_rate, tx_bytes_per_sec: tx_rate },
            modules: modules_out,
        };
        *guard = Some(Previous {
            at: now,
            cpu: cpu_now,
            net: net_now,
            procs: proc_now,
            pid_set: modules.to_vec(),
            cached: resources.clone(),
        });
        resources
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_percent_needs_two_samples_and_counts_idle() {
        let a = parse_cpu_stat("cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 50 0 50 400 0 0 0 0\n").unwrap();
        let b = parse_cpu_stat("cpu  150 0 150 900 0 0 0 0 0 0\ncpu0 75 0 75 450 0 0 0 0\n").unwrap();
        // total +200, idle +100 -> 50% sibuk.
        assert_eq!(cpu_percent(a, b), Some(50.0));
        assert_eq!(cpu_percent(b, a), None, "penghitung mundur bukan angka");
        assert_eq!(logical_cores("cpu  1 2 3 4\ncpu0 1 2 3 4\ncpu1 1 2 3 4\n"), Some(2));
    }

    #[test]
    fn meminfo_used_is_total_minus_available() {
        let m = parse_meminfo("MemTotal:       16384000 kB\nMemFree:         1000000 kB\nMemAvailable:    8192000 kB\n");
        assert_eq!(m.total_bytes, Some(16_384_000 * 1024));
        assert_eq!(m.used_bytes, Some(8_192_000 * 1024));
        assert_eq!(m.percent, Some(50.0));
        let kosong = parse_meminfo("");
        assert!(kosong.total_bytes.is_none() && kosong.percent.is_none(), "tidak terbaca = null, bukan 0");
    }

    #[test]
    fn net_dev_excludes_loopback() {
        let text = "Inter-|   Receive                                                |  Transmit\n face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n    lo: 1000 1 0 0 0 0 0 0 1000 1 0 0 0 0 0 0\n  eth0: 2000 2 0 0 0 0 0 0 500 2 0 0 0 0 0 0\n";
        assert_eq!(parse_net_dev(text), Some((2000, 500)));
        assert_eq!(rate(2000, 4000, 2.0), Some(1000.0));
        assert_eq!(rate(4000, 2000, 2.0), None);
    }

    #[test]
    fn proc_stat_parses_comm_with_spaces_and_parens() {
        // kolom: pid (comm) state ppid pgrp session tty tpgid flags minflt
        // cminflt majflt cmajflt utime stime cutime cstime priority nice
        // threads itrealvalue starttime ...
        let text = "123 (llama server) x) S 1 2 3 0 -1 0 0 0 0 0 30 12 0 0 20 0 4 0 9999 0";
        let s = parse_proc_stat(text).unwrap();
        assert_eq!((s.ticks, s.start_time), (42, 9999));
        assert_eq!(parse_proc_rss("Name:\tx\nVmRSS:\t  2048 kB\n"), Some(2048 * 1024));
        assert!(parse_proc_rss("Name:\tx\n").is_none());
    }

    #[test]
    fn first_sample_has_null_rates_but_real_totals() {
        let sampler = ResourceSampler::default();
        let first = sampler.sample(Path::new("/tmp"), &[("application".into(), Some(std::process::id())), ("whisper".into(), None)]);
        assert!(first.sample_interval_ms.is_none());
        assert!(first.cpu.percent.is_none(), "sampel pertama tidak boleh mengarang persen CPU");
        assert!(first.network.rx_bytes_per_sec.is_none());
        assert!(first.modules[0].cpu_percent.is_none());
        assert!(first.modules[1].pid.is_none() && first.modules[1].memory_bytes.is_none());
        if Path::new("/proc/meminfo").exists() {
            assert!(first.memory.total_bytes.unwrap_or(0) > 0);
            assert!(first.modules[0].memory_bytes.unwrap_or(0) > 0);
        }
        // Cache: panggilan langsung berikutnya mengembalikan sampel yang sama.
        let cached = sampler.sample(Path::new("/tmp"), &[("application".into(), Some(std::process::id())), ("whisper".into(), None)]);
        assert_eq!(cached.sampled_at, first.sampled_at);
        assert!(cached.cpu.percent.is_none());
    }
}
