//! Impor video dari tautan lewat yt-dlp: unduh ke folder sementara, validasi isi (FFprobe), lalu masuk
//! Pustaka sebagai media biasa sehingga konversi, transkripsi, dan fitur AI berikutnya langsung berlaku.
//!
//! Keamanan: opt-in (GENVORA_YTDLP_ENABLED), URL awal divalidasi anti-SSRF, durasi/ukuran/resolusi dibatasi,
//! siaran langsung ditolak, argumen tidak lewat shell, hasil divalidasi isinya. yt-dlp mengikuti redirect sendiri
//! (risiko sisa; lihat README bagian 10). Tidak melewati DRM atau login.
use crate::{
    jobs::Job,
    sources,
    transcode::RunError,
    upload::{finalize_upload, sanitize_display_name},
    url_guard, SharedState,
};
use std::{path::{Path, PathBuf}, process::Stdio};
use tokio::{io::{AsyncBufReadExt, AsyncReadExt, BufReader}, process::Command};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const VIDEO_EXTS: [&str; 4] = ["mp4", "mkv", "webm", "mov"];

/// URL asal yang disimpan di metadata media: tanpa query/fragmen, yang dapat memuat
/// token tanda tangan atau pelacak. URL utuh hanya dipakai job yang sedang berjalan.
/// Konsekuensi yang disadari: tautan seperti `watch?v=...` kehilangan id videonya.
pub fn stored_source_url(url: &str) -> String {
    url.split(['?', '#']).next().unwrap_or_default().to_string()
}

/// Total byte berkas langsung di folder impor (yt-dlp menulis rata di sana).
async fn dir_bytes(dir: &Path) -> u64 {
    let Ok(mut rd) = tokio::fs::read_dir(dir).await else { return 0 };
    let mut total = 0u64;
    while let Ok(Some(e)) = rd.next_entry().await {
        if let Ok(m) = e.metadata().await {
            if m.is_file() {
                total = total.saturating_add(m.len());
            }
        }
    }
    total
}

/// Batas folder sementara impor: `--max-filesize` tidak selalu berlaku (ukuran tak
/// diketahui/HLS) dan penggabungan menampung video + audio + hasil. Tiga kali batas
/// unggahan plus kelonggaran memberi ruang gabungan normal tanpa membiarkan disk penuh.
fn temp_limit(max_upload_bytes: u64) -> u64 {
    max_upload_bytes.saturating_mul(3).saturating_add(64 * 1024 * 1024)
}

pub fn download_args(url: &str, out_template: &Path, max_bytes: u64, max_minutes: u64, max_height: u32) -> Vec<String> {
    let mut a: Vec<String> = [
        "--ignore-config", "--no-playlist", "--no-warnings", "--quiet", "--progress", "--newline", "--restrict-filenames", "--no-mtime",
        "--socket-timeout", "15", "--retries", "3", "--progress-template",
        "download:dl:%(progress.downloaded_bytes)s/%(progress.total_bytes)s/%(progress.total_bytes_estimate)s",
    ]
    .map(String::from)
    .to_vec();
    a.extend(["--max-filesize".into(), max_bytes.to_string()]);
    // bukan siaran langsung; durasi dibatasi (durasi tidak diketahui tetap lolos, ukuran dibatasi --max-filesize)
    a.extend(["--match-filter".into(), format!("!is_live & duration<=?{}", max_minutes * 60)]);
    a.extend(["-f".into(), format!("bv*[height<={h}]+ba/b[height<={h}]/b", h = max_height)]);
    a.extend(["--merge-output-format".into(), "mp4/mkv".into(), "-o".into(), out_template.to_string_lossy().to_string(), "--".into(), url.to_string()]);
    a
}

/// `dl:<diunduh>/<total>/<perkiraan>` -> 0..1 (NA diabaikan).
pub fn parse_progress(line: &str) -> Option<f64> {
    let rest = line.trim().strip_prefix("dl:")?;
    let mut it = rest.split('/').map(|x| x.trim().parse::<f64>().ok());
    let (done, total, estimate) = (it.next()??, it.next()?, it.next()?);
    let total = total.or(estimate).filter(|t| *t > 0.0)?;
    Some((done / total).clamp(0.0, 1.0))
}

/// Ambil pesan kesalahan yang berguna dari stderr yt-dlp.
pub fn error_hint(stderr: &str) -> String {
    let line = stderr.lines().rev().find(|l| l.contains("ERROR")).or_else(|| stderr.lines().rev().find(|l| !l.trim().is_empty())).unwrap_or("yt-dlp gagal");
    let cleaned: String = line.trim().trim_start_matches("ERROR:").trim().chars().filter(|c| !c.is_control()).take(200).collect();
    format!("Unduhan gagal: {cleaned}")
}

async fn find_output(dir: &Path) -> Option<(PathBuf, u64)> {
    let mut rd = tokio::fs::read_dir(dir).await.ok()?;
    let mut best: Option<(PathBuf, u64)> = None;
    while let Ok(Some(e)) = rd.next_entry().await {
        let (p, ty) = (e.path(), e.file_type().await.ok()?);
        let ext = p.extension().and_then(|x| x.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
        if ty.is_file() && VIDEO_EXTS.contains(&ext.as_str()) {
            let size = e.metadata().await.ok()?.len();
            if best.as_ref().map(|(_, s)| size > *s).unwrap_or(true) {
                best = Some((p, size));
            }
        }
    }
    best
}

/// Judul -> nama tampilan yang aman (tanpa pemisah path) dengan ekstensi file hasil.
pub fn display_name_for(title: Option<&str>, file: &Path) -> String {
    let ext = file.extension().and_then(|x| x.to_str()).unwrap_or("mp4");
    let base: String = title.unwrap_or("video").chars().map(|c| if c == '/' || c == '\\' { '-' } else { c }).collect();
    let base = sanitize_display_name(&base);
    format!("{}.{ext}", base.trim_end_matches('.'))
}

pub async fn run(st: &SharedState, job: &Job, cancel: CancellationToken) -> Result<(), RunError> {
    let fail = |m: String| RunError::Failed(m);
    let url = job.params.as_ref().and_then(|p| p["url"].as_str()).ok_or_else(|| fail("Job impor tanpa URL".into()))?.to_string();
    if !st.config.ytdlp_enabled {
        return Err(fail("Impor dari tautan tidak diaktifkan (GENVORA_YTDLP_ENABLED=1).".into()));
    }
    let checked = url_guard::check(&url, st.config.allow_private_urls).await.map_err(|e| fail(e.message().to_string()))?;

    // 1) metadata dulu: tolak siaran langsung / terlalu panjang sebelum mengunduh apa pun
    let info = tokio::select! {
        _ = cancel.cancelled() => return Err(RunError::Cancelled),
        r = sources::fetch_info(&st.config.ytdlp_bin, &checked.normalized) => r.map_err(fail)?,
    };
    if info["is_live"].as_bool().unwrap_or(false) || info["live_status"].as_str() == Some("is_live") {
        return Err(fail("Siaran langsung tidak dapat diimpor.".into()));
    }
    let limit_secs = st.config.import_max_minutes * 60;
    if let Some(d) = info["duration"].as_f64() {
        if d > limit_secs as f64 {
            return Err(fail(format!("Durasi video {:.0} menit melebihi batas impor {} menit.", d / 60.0, st.config.import_max_minutes)));
        }
    }
    let title = info["title"].as_str().map(str::to_string);

    // 2) unduh ke folder sementara (selalu dibersihkan)
    let dir = st.storage.import_dir(job.id);
    tokio::fs::create_dir_all(&dir).await.map_err(|e| fail(e.to_string()))?;
    let result = download_and_ingest(st, job, &cancel, &checked.normalized, title.as_deref(), &dir).await;
    let _ = tokio::fs::remove_dir_all(&dir).await;
    result
}

async fn download_and_ingest(st: &SharedState, job: &Job, cancel: &CancellationToken, url: &str, title: Option<&str>, dir: &Path) -> Result<(), RunError> {
    let fail = |m: String| RunError::Failed(m);
    let template = dir.join("video.%(ext)s");
    let args = download_args(url, &template, st.config.max_upload_bytes, st.config.import_max_minutes, st.config.import_max_height);
    let mut cmd = Command::new(&st.config.ytdlp_bin);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| fail(format!("yt-dlp tidak dapat dijalankan: {e}")))?;
    let stdout = child.stdout.take().expect("stdout piped");
    let mut stderr = child.stderr.take().expect("stderr piped");
    let err_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        let _ = (&mut stderr).take(16 * 1024).read_to_end(&mut buf).await;
        String::from_utf8_lossy(&buf).to_string()
    });

    let mut lines = BufReader::new(stdout).lines();
    let mut best = 0.0f64; // progres monoton: video dan audio diunduh bergantian
    // Penjaga disk: unduhan yang ukurannya tidak diketahui yt-dlp tetap berhenti di batas folder.
    let mut watchdog = tokio::time::interval(std::time::Duration::from_secs(5));
    watchdog.tick().await; // tick pertama interval langsung; pemeriksaan mulai 5 detik lagi
    loop {
        tokio::select! {
            _ = cancel.cancelled() => {
                let _ = child.kill().await;
                return Err(RunError::Cancelled);
            }
            _ = watchdog.tick() => {
                if dir_bytes(dir).await > temp_limit(st.config.max_upload_bytes) {
                    let _ = child.kill().await;
                    return Err(fail("Unduhan dihentikan: folder sementara melewati batas ukuran.".into()));
                }
            }
            line = lines.next_line() => match line {
                Ok(Some(l)) => if let Some(p) = parse_progress(&l) {
                    if p > best { best = p; st.jobs.set_progress(job.id, best * 0.9).await; }
                },
                _ => break,
            }
        }
    }
    let status = child.wait().await.map_err(|e| fail(e.to_string()))?;
    let stderr_text = err_task.await.unwrap_or_default();
    if cancel.is_cancelled() {
        return Err(RunError::Cancelled);
    }
    if !status.success() {
        return Err(fail(error_hint(&stderr_text)));
    }

    // 3) hasil harus satu file video yang tidak melebihi batas
    let (file, size) = find_output(dir).await.ok_or_else(|| fail("yt-dlp tidak menghasilkan file video (mungkin terkena batas durasi/ukuran).".into()))?;
    if size > st.config.max_upload_bytes {
        return Err(fail(format!("File hasil unduhan melebihi batas {} MB.", st.config.max_upload_bytes / (1024 * 1024))));
    }
    st.jobs.set_progress(job.id, 0.95).await;

    // 4) validasi isi + masuk Pustaka (sama seperti upload)
    let id = Uuid::new_v4();
    let rec = finalize_upload(st, &file, size, display_name_for(title, &file), id).await.map_err(|e| fail(e.user_message()))?;
    let source = stored_source_url(url);
    let _ = st.storage.update_record(rec.id, |r| r.source_url = Some(source)).await;
    st.jobs.set_media(job.id, rec.id).await.map_err(|e| fail(e.user_message()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_are_safe_and_bounded() {
        let a = download_args("https://x.test/v?a=1&b=2", Path::new("/t/video.%(ext)s"), 1000, 90, 720);
        let j = a.join(" ");
        assert!(j.contains("--no-playlist") && j.contains("--ignore-config") && j.contains("--max-filesize 1000"));
        assert!(j.contains("duration<=?5400") && j.contains("!is_live") && j.contains("height<=720"));
        // URL selalu setelah "--" sehingga tidak bisa dibaca sebagai opsi
        let dd = a.iter().position(|x| x == "--").unwrap();
        assert_eq!(a[dd + 1], "https://x.test/v?a=1&b=2");
        assert_eq!(dd + 2, a.len());
        let evil = download_args("--exec=rm -rf /", Path::new("/t/v.%(ext)s"), 1, 1, 720);
        assert_eq!(evil.iter().position(|x| x == "--").map(|i| evil[i + 1].as_str()), Some("--exec=rm -rf /"));
    }

    #[test]
    fn progress_parsing() {
        assert_eq!(parse_progress("dl:500/1000/NA"), Some(0.5));
        assert_eq!(parse_progress("dl:500/NA/2000"), Some(0.25));
        assert_eq!(parse_progress("dl:5000/1000/NA"), Some(1.0));
        assert_eq!(parse_progress("dl:NA/NA/NA"), None);
        assert_eq!(parse_progress("dl:10/NA/NA"), None);
        assert_eq!(parse_progress("[download] 5%"), None);
    }

    #[test]
    fn error_hints_are_short_and_clean() {
        assert_eq!(error_hint("WARNING: x\nERROR: [youtube] abc: Video unavailable\n"), "Unduhan gagal: [youtube] abc: Video unavailable");
        assert!(error_hint(&format!("ERROR: {}", "x".repeat(900))).chars().count() < 230);
        assert_eq!(error_hint(""), "Unduhan gagal: yt-dlp gagal");
    }

    #[test]
    fn display_names_cannot_escape_paths() {
        assert_eq!(display_name_for(Some("AC/DC \\ Live"), Path::new("/t/video.mp4")), "AC-DC - Live.mp4");
        assert_eq!(display_name_for(None, Path::new("/t/video.mkv")), "video.mkv");
        assert_eq!(display_name_for(Some("  "), Path::new("/t/video.mp4")), "video.mp4");
        assert_eq!(display_name_for(Some("Akhir titik..."), Path::new("/t/video.mp4")), "Akhir titik.mp4");
    }

    #[test]
    fn stored_source_url_drops_query_and_fragment() {
        assert_eq!(stored_source_url("https://x.test/v/123?token=rahasia&sig=abc#t=5"), "https://x.test/v/123");
        assert_eq!(stored_source_url("https://x.test/v/123"), "https://x.test/v/123");
        assert_eq!(stored_source_url("https://x.test/watch?v=abc"), "https://x.test/watch");
        assert!(temp_limit(100) > 300 && temp_limit(u64::MAX) == u64::MAX, "tanpa overflow");
    }

    #[tokio::test]
    async fn dir_bytes_sums_flat_files_only() {
        let dir = std::env::temp_dir().join(format!("genvora-import-{}", Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("video.mp4.part"), vec![0u8; 1000]).unwrap();
        std::fs::write(dir.join("video.m4a.part"), vec![0u8; 500]).unwrap();
        std::fs::write(dir.join("sub/abaikan"), vec![0u8; 9999]).unwrap();
        assert_eq!(dir_bytes(&dir).await, 1500);
        assert_eq!(dir_bytes(&dir.join("tidak-ada")).await, 0);
        let _ = std::fs::remove_dir_all(dir);
    }
}
