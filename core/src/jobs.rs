//! Job Manager: antrean persisten (SQLite), progres, pembatalan, dan event real-time (SSE).
use crate::{
    db::{now_secs, Db},
    error::ApiError,
};
use rusqlite::{params, OptionalExtension, Row};
use serde::Serialize;
use std::{collections::HashMap, sync::Mutex, time::Duration};
use tokio::sync::{broadcast, Notify};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    PreparePlayback,
    Transcribe,
    ImportUrl,
    Translate,
    ImportCloud,
    TrimVideo,
}

impl JobKind {
    pub fn as_str(self) -> &'static str {
        match self {
            JobKind::PreparePlayback => "prepare_playback",
            JobKind::Transcribe => "transcribe",
            JobKind::ImportUrl => "import_url",
            JobKind::Translate => "translate",
            JobKind::ImportCloud => "import_cloud",
            JobKind::TrimVideo => "trim_video",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "prepare_playback" => Some(JobKind::PreparePlayback),
            "transcribe" => Some(JobKind::Transcribe),
            "import_url" => Some(JobKind::ImportUrl),
            "translate" => Some(JobKind::Translate),
            "import_cloud" => Some(JobKind::ImportCloud),
            "trim_video" => Some(JobKind::TrimVideo),
            _ => None,
        }
    }
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            JobStatus::Queued => "queued",
            JobStatus::Running => "running",
            JobStatus::Succeeded => "succeeded",
            JobStatus::Failed => "failed",
            JobStatus::Cancelled => "cancelled",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "queued" => JobStatus::Queued,
            "running" => JobStatus::Running,
            "succeeded" => JobStatus::Succeeded,
            "failed" => JobStatus::Failed,
            "cancelled" => JobStatus::Cancelled,
            _ => return None,
        })
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct Job {
    pub id: Uuid,
    pub kind: JobKind,
    pub media_id: Option<Uuid>,
    pub status: JobStatus,
    pub progress: f64,
    pub error: Option<String>,
    /// Parameter job (JSON), mis. bahasa untuk transkripsi.
    pub params: Option<serde_json::Value>,
    pub attempts: u32,
    pub created_at: u64,
    pub updated_at: u64,
}

/// Statistik dashboard padat (rev3): agregat job nyata dari SQLite agar KPI
/// dan grafik tidak bergantung pada daftar job yang dibatasi halaman.
/// `avg_completion_secs` adalah rata-rata `updated_at - created_at` job
/// succeeded (termasuk waktu antre), bukan waktu proses murni.
#[derive(Serialize, Clone, Debug, Default)]
pub struct DashboardTotals {
    pub queued: u64,
    pub running: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub avg_completion_secs: Option<f64>,
}

#[derive(Serialize, Clone, Debug)]
pub struct DashboardKindStats {
    pub kind: JobKind,
    pub total: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub active: u64,
    pub avg_completion_secs: Option<f64>,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct DashboardDayStats {
    /// Tanggal lokal server `YYYY-MM-DD` (hari job dibuat).
    pub day: String,
    pub prepare_playback: u64,
    pub transcribe: u64,
    pub import_url: u64,
    pub translate: u64,
    pub import_cloud: u64,
    pub trim_video: u64,
    pub failed: u64,
    pub total: u64,
}

#[derive(Serialize, Clone, Debug)]
pub struct DashboardStats {
    pub generated_at: u64,
    pub days: u32,
    pub totals: DashboardTotals,
    pub by_kind: Vec<DashboardKindStats>,
    pub daily: Vec<DashboardDayStats>,
}

const COLS: &str = "id, kind, media_id, status, progress, error, attempts, created_at, updated_at, params";

/// Jenis job yang dikenal versi ini. Storage bisa berisi baris dari cabang/versi lain
/// (mis. job versi lebih baru): baris seperti itu dilewati di semua jalur baca/antre dan
/// tidak diubah (kecuali ikut terhapus bila medianya sendiri dihapus), agar satu baris asing tidak menggagalkan daftar job
/// atau membuat worker mencoba menjalankan job yang tidak dikenalnya.
const KNOWN_KINDS: &str = "kind IN ('prepare_playback', 'transcribe', 'import_url', 'translate', 'import_cloud', 'trim_video')";

fn conv<E: std::error::Error + Send + Sync + 'static>(i: usize, e: E) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(i, rusqlite::types::Type::Text, Box::new(e))
}

#[derive(Debug)]
struct BadValue(&'static str);
impl std::fmt::Display for BadValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "nilai tidak dikenal: {}", self.0)
    }
}
impl std::error::Error for BadValue {}

fn row_to_job(r: &Row) -> rusqlite::Result<Job> {
    let id: String = r.get(0)?;
    let kind: String = r.get(1)?;
    let media: Option<String> = r.get(2)?;
    let status: String = r.get(3)?;
    Ok(Job {
        id: Uuid::parse_str(&id).map_err(|e| conv(0, e))?,
        kind: JobKind::parse(&kind).ok_or_else(|| conv(1, BadValue("kind")))?,
        media_id: media.map(|m| Uuid::parse_str(&m).map_err(|e| conv(2, e))).transpose()?,
        status: JobStatus::parse(&status).ok_or_else(|| conv(3, BadValue("status")))?,
        progress: r.get(4)?,
        error: r.get(5)?,
        attempts: r.get::<_, i64>(6)? as u32,
        created_at: r.get::<_, i64>(7)? as u64,
        updated_at: r.get::<_, i64>(8)? as u64,
        params: r.get::<_, Option<String>>(9)?.and_then(|p| serde_json::from_str(&p).ok()),
    })
}

/// Event perubahan job untuk SSE. Penghapusan hanya dipancarkan sesudah baris
/// benar-benar terhapus dari DB, tidak pernah optimistic.
#[derive(Clone, Debug)]
pub enum JobEvent {
    Updated(Job),
    Deleted { id: Uuid },
}

pub struct JobManager {
    db: Db,
    events: broadcast::Sender<JobEvent>,
    wake: Notify,
    /// job_id -> (media_id, token pembatalan) untuk job yang sedang berjalan
    running: Mutex<HashMap<Uuid, (Option<Uuid>, CancellationToken)>>,
    last_progress: Mutex<HashMap<Uuid, f64>>,
}

impl JobManager {
    pub fn new(db: Db) -> Self {
        let (events, _) = broadcast::channel(256);
        Self { db, events, wake: Notify::new(), running: Mutex::new(HashMap::new()), last_progress: Mutex::new(HashMap::new()) }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<JobEvent> {
        self.events.subscribe()
    }

    pub async fn wait_for_work(&self) {
        tokio::select! {
            _ = self.wake.notified() => {}
            _ = tokio::time::sleep(Duration::from_secs(5)) => {}
        }
    }

    fn emit(&self, job: &Job) {
        let _ = self.events.send(JobEvent::Updated(job.clone()));
    }

    fn emit_deleted(&self, id: Uuid) {
        let _ = self.events.send(JobEvent::Deleted { id });
    }

    /// Job yang tertahan "running" karena proses mati dilanjutkan dari awal.
    pub async fn recover(&self) -> Result<(), ApiError> {
        let now = now_secs() as i64;
        let unknown = self
            .db
            .call(move |c| {
                c.execute(&format!("UPDATE jobs SET status='queued', progress=0, updated_at=?1 WHERE status='running' AND {KNOWN_KINDS}"), [now])?;
                c.query_row(&format!("SELECT COUNT(*) FROM jobs WHERE NOT ({KNOWN_KINDS})"), [], |r| r.get::<_, i64>(0))
            })
            .await?;
        if unknown > 0 {
            tracing::warn!("{unknown} job dengan jenis tidak dikenal dilewati (kemungkinan dari versi lain); datanya tidak diubah");
        }
        self.wake.notify_one();
        Ok(())
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<Job>, ApiError> {
        self.db
            .call(move |c| c.query_row(&format!("SELECT {COLS} FROM jobs WHERE id=?1 AND {KNOWN_KINDS}"), [id.to_string()], row_to_job).optional())
            .await
    }

    pub async fn list(&self, limit: u32) -> Result<Vec<Job>, ApiError> {
        Ok(self.list_page(limit, 0, None, None).await?.0)
    }

    /// Satu halaman job + total yang cocok dengan saringan.
    ///
    /// Urutan (v0.6, disengaja): job AKTIF selalu lebih dulu — `running`, lalu
    /// `queued` dari yang paling lama menunggu — baru job selesai dari yang
    /// terbaru. Dengan urutan lama (terbaru dulu) job antre lama dapat hilang
    /// dari halaman pertama begitu riwayat melewati batas; sekarang tidak,
    /// selama job aktif sendiri muat dalam `limit`.
    pub async fn list_page(&self, limit: u32, offset: u32, status: Option<JobStatus>, kind: Option<JobKind>) -> Result<(Vec<Job>, u64), ApiError> {
        let (status, kind) = (status.map(|s| s.as_str().to_string()), kind.map(|k| k.as_str().to_string()));
        self.db
            .call(move |c| {
                let filter = format!("{KNOWN_KINDS} AND (?1 IS NULL OR status = ?1) AND (?2 IS NULL OR kind = ?2)");
                let total: i64 = c.query_row(&format!("SELECT COUNT(*) FROM jobs WHERE {filter}"), rusqlite::params![status, kind], |r| r.get(0))?;
                let mut st = c.prepare(&format!(
                    "SELECT {COLS} FROM jobs WHERE {filter} \
                     ORDER BY CASE status WHEN 'running' THEN 0 WHEN 'queued' THEN 1 ELSE 2 END, \
                              CASE WHEN status IN ('running','queued') THEN created_at ELSE -created_at END, \
                              CASE WHEN status IN ('running','queued') THEN rowid ELSE -rowid END \
                     LIMIT ?3 OFFSET ?4"
                ))?;
                let rows = st.query_map(rusqlite::params![status, kind, limit, offset], row_to_job)?.collect::<rusqlite::Result<Vec<_>>>()?;
                Ok((rows, total.max(0) as u64))
            })
            .await
    }

    /// Jumlah job dikenal per status (halaman pemantauan provider).
    pub async fn counts(&self) -> Result<std::collections::HashMap<String, u64>, ApiError> {
        self.db
            .call(move |c| {
                let mut out: std::collections::HashMap<String, u64> =
                    ["queued", "running", "succeeded", "failed", "cancelled"].iter().map(|s| (s.to_string(), 0)).collect();
                let mut st = c.prepare(&format!("SELECT status, COUNT(*) FROM jobs WHERE {KNOWN_KINDS} GROUP BY status"))?;
                let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
                for (status, n) in rows {
                    if let Some(v) = out.get_mut(&status) {
                        *v = n.max(0) as u64;
                    }
                }
                Ok(out)
            })
            .await
    }


    /// Agregat dashboard: total per status/jenis (sepanjang riwayat yang
    /// masih tersimpan) + hitungan harian `days` hari terakhir menurut
    /// tanggal lokal server. Hanya job jenis dikenal; tanpa judul, path,
    /// URL, atau data pribadi.
    pub async fn dashboard_stats(&self, days: u32) -> Result<DashboardStats, ApiError> {
        let days = days.clamp(7, 90);
        self.db
            .call(move |c| {
                let mut totals = DashboardTotals::default();
                {
                    let mut st = c.prepare(&format!(
                        "SELECT status, COUNT(*), AVG(CASE WHEN status='succeeded' AND updated_at>=created_at THEN updated_at-created_at END) FROM jobs WHERE {KNOWN_KINDS} GROUP BY status"
                    ))?;
                    let rows = st.query_map([], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<f64>>(2)?))
                    })?;
                    for row in rows {
                        let (status, n, avg) = row?;
                        let n = n.max(0) as u64;
                        match status.as_str() {
                            "queued" => totals.queued = n,
                            "running" => totals.running = n,
                            "succeeded" => {
                                totals.succeeded = n;
                                totals.avg_completion_secs = avg.filter(|v| v.is_finite() && *v >= 0.0);
                            }
                            "failed" => totals.failed = n,
                            "cancelled" => totals.cancelled = n,
                            _ => {}
                        }
                    }
                }
                let kinds = [
                    JobKind::Transcribe,
                    JobKind::Translate,
                    JobKind::ImportUrl,
                    JobKind::ImportCloud,
                    JobKind::PreparePlayback,
                    JobKind::TrimVideo,
                ];
                let mut by_kind: Vec<DashboardKindStats> = kinds
                    .iter()
                    .map(|kind| DashboardKindStats { kind: *kind, total: 0, succeeded: 0, failed: 0, active: 0, avg_completion_secs: None })
                    .collect();
                {
                    let mut st = c.prepare(&format!(
                        "SELECT kind, COUNT(*),                          SUM(status='succeeded'), SUM(status='failed'), SUM(status IN ('queued','running')),                          AVG(CASE WHEN status='succeeded' AND updated_at>=created_at THEN updated_at-created_at END)                          FROM jobs WHERE {KNOWN_KINDS} GROUP BY kind"
                    ))?;
                    let rows = st.query_map([], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, i64>(2)?,
                            r.get::<_, i64>(3)?,
                            r.get::<_, i64>(4)?,
                            r.get::<_, Option<f64>>(5)?,
                        ))
                    })?;
                    for row in rows {
                        let (kind, total, succeeded, failed, active, avg) = row?;
                        if let Some(slot) = by_kind.iter_mut().find(|k| k.kind.as_str() == kind) {
                            slot.total = total.max(0) as u64;
                            slot.succeeded = succeeded.max(0) as u64;
                            slot.failed = failed.max(0) as u64;
                            slot.active = active.max(0) as u64;
                            slot.avg_completion_secs = avg.filter(|v| v.is_finite() && *v >= 0.0);
                        }
                    }
                }
                let mut daily: Vec<DashboardDayStats> = Vec::new();
                {
                    let modifier = format!("-{} days", days - 1);
                    let mut st = c.prepare(&format!(
                        "SELECT date(created_at, 'unixepoch', 'localtime') AS day, kind, status, COUNT(*)                          FROM jobs WHERE {KNOWN_KINDS}                          AND date(created_at, 'unixepoch', 'localtime') >= date('now', 'localtime', ?1)                          GROUP BY day, kind, status ORDER BY day"
                    ))?;
                    let rows = st.query_map([modifier], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?))
                    })?;
                    for row in rows {
                        let (day, kind, status, n) = row?;
                        let n = n.max(0) as u64;
                        if daily.last().map(|d: &DashboardDayStats| d.day.as_str()) != Some(day.as_str()) {
                            daily.push(DashboardDayStats { day: day.clone(), ..Default::default() });
                        }
                        let slot = daily.last_mut().expect("hari baru saja ditambah");
                        match kind.as_str() {
                            "prepare_playback" => slot.prepare_playback += n,
                            "transcribe" => slot.transcribe += n,
                            "import_url" => slot.import_url += n,
                            "translate" => slot.translate += n,
                            "import_cloud" => slot.import_cloud += n,
                            "trim_video" => slot.trim_video += n,
                            _ => {}
                        }
                        if status == "failed" {
                            slot.failed += n;
                        }
                        slot.total += n;
                    }
                }
                Ok(DashboardStats { generated_at: now_secs(), days, totals, by_kind, daily })
            })
            .await
    }

    /// Job aktif per jenis untuk peringatan sebelum modul dimatikan.
    pub async fn active_counts(&self, kind: JobKind) -> Result<(u64, u64), ApiError> {
        self.db
            .call(move |c| {
                let queued: i64 = c.query_row(
                    "SELECT COUNT(*) FROM jobs WHERE kind=?1 AND status='queued'",
                    [kind.as_str()],
                    |r| r.get(0),
                )?;
                let running: i64 = c.query_row(
                    "SELECT COUNT(*) FROM jobs WHERE kind=?1 AND status='running'",
                    [kind.as_str()],
                    |r| r.get(0),
                )?;
                Ok((queued.max(0) as u64, running.max(0) as u64))
            })
            .await
    }


    /// Job aktif jenis tertentu untuk satu media, bila ada.
    pub async fn active_job(&self, media_id: Uuid, kind: JobKind) -> Result<Option<Job>, ApiError> {
        let (m, k) = (media_id.to_string(), kind.as_str());
        self.db
            .call(move |c| {
                c.query_row(
                    &format!("SELECT {COLS} FROM jobs WHERE media_id=?1 AND kind=?2 AND status IN ('queued','running') ORDER BY created_at, rowid LIMIT 1"),
                    params![m, k],
                    row_to_job,
                )
                .optional()
            })
            .await
    }

    /// Apakah pernah ada job jenis ini untuk media (status apa pun).
    /// Dipakai retry potong agar rantai lanjutan tidak dibuat ganda.
    pub async fn has_job(&self, media_id: Uuid, kind: JobKind) -> Result<bool, ApiError> {
        let (m, k) = (media_id.to_string(), kind.as_str());
        self.db
            .call(move |c| {
                c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM jobs WHERE media_id=?1 AND kind=?2)",
                    params![m, k],
                    |r| r.get::<_, bool>(0),
                )
            })
            .await
    }

    /// Antrekan potong secara eksklusif untuk satu sumber (v0.15.0).
    /// - ID output yang sama selalu mengembalikan job lama (idempoten untuk
    ///   respons TUS yang hilang), termasuk bila job itu sudah terminal.
    /// - Job aktif lain untuk sumber yang sama adalah konflik jelas, bukan
    ///   diam-diam mengembalikan rentang lama.
    pub async fn enqueue_trim_exclusive(&self, media_id: Uuid, params_value: serde_json::Value) -> Result<Job, ApiError> {
        let output = params_value["output_media_id"].as_str().unwrap_or_default().to_string();
        let params_text = params_value.to_string();
        let id = Uuid::new_v4();
        let now = now_secs() as i64;
        let media = media_id.to_string();
        let outcome = self
            .db
            .call(move |c| {
                let tx = c.transaction()?;
                let mut st = tx.prepare(&format!(
                    "SELECT {COLS} FROM jobs WHERE media_id=?1 AND kind='trim_video' ORDER BY created_at, rowid"
                ))?;
                let rows = st.query_map([&media], row_to_job)?.collect::<rusqlite::Result<Vec<_>>>()?;
                drop(st);
                if let Some(existing) = rows.iter().find(|j| {
                    j.params.as_ref().and_then(|p| p["output_media_id"].as_str()) == Some(output.as_str())
                }) {
                    let existing = existing.clone();
                    tx.commit()?;
                    return Ok(Ok((existing, false)));
                }
                let active_other: bool = tx.query_row(
                    &format!("SELECT EXISTS(SELECT 1 FROM jobs WHERE media_id=?1 AND status IN ('queued','running') AND {KNOWN_KINDS})"),
                    [&media],
                    |r| r.get(0),
                )?;
                if active_other {
                    return Ok(Err(ApiError::Conflict(
                        "Video ini sedang diproses pekerjaan lain. Tunggu selesai atau batalkan pekerjaan itu dulu sebelum memotong.".into(),
                    )));
                }
                tx.execute(
                    "INSERT INTO jobs (id, kind, media_id, status, progress, attempts, created_at, updated_at, params) VALUES (?1, 'trim_video', ?2, 'queued', 0, 0, ?3, ?3, ?4)",
                    params![id.to_string(), media, now, params_text],
                )?;
                let j = tx.query_row(&format!("SELECT {COLS} FROM jobs WHERE id=?1"), [id.to_string()], row_to_job)?;
                tx.commit()?;
                Ok(Ok((j, true)))
            })
            .await?;
        let (job, created) = outcome?;
        if created {
            self.emit(&job);
            self.wake.notify_one();
        }
        Ok(job)
    }

    /// Menambah job. Bila sudah ada job aktif (queued/running) untuk media+jenis yang sama, job itu dikembalikan.
    pub async fn enqueue(&self, kind: JobKind, media_id: Option<Uuid>) -> Result<Job, ApiError> {
        self.enqueue_with(kind, media_id, None).await
    }

    pub async fn enqueue_with(&self, kind: JobKind, media_id: Option<Uuid>, params: Option<serde_json::Value>) -> Result<Job, ApiError> {
        let params = params.map(|p| p.to_string());
        let id = Uuid::new_v4();
        let now = now_secs() as i64;
        let media = media_id.map(|m| m.to_string());
        let job = self
            .db
            .call(move |c| {
                let tx = c.transaction()?;
                // Dedupe: job aktif untuk media yang sama; untuk job tanpa media (impor) menurut parameternya.
                let existing = tx
                    .query_row(
                        &format!(
                            "SELECT {COLS} FROM jobs WHERE kind=?1 AND status IN ('queued','running') AND \
                             ((?2 IS NOT NULL AND media_id=?2) OR (?2 IS NULL AND media_id IS NULL AND params IS ?3)) LIMIT 1"
                        ),
                        params![kind.as_str(), media, params],
                        row_to_job,
                    )
                    .optional()?;
                if let Some(j) = existing {
                    tx.commit()?;
                    return Ok((j, false));
                }
                tx.execute(
                    "INSERT INTO jobs (id, kind, media_id, status, progress, attempts, created_at, updated_at, params) VALUES (?1, ?2, ?3, 'queued', 0, 0, ?4, ?4, ?5)",
                    params![id.to_string(), kind.as_str(), media, now, params],
                )?;
                let j = tx.query_row(&format!("SELECT {COLS} FROM jobs WHERE id=?1"), [id.to_string()], row_to_job)?;
                tx.commit()?;
                Ok((j, true))
            })
            .await?;
        if job.1 {
            self.emit(&job.0);
            self.wake.notify_one();
        }
        Ok(job.0)
    }

    /// Mengaitkan job (mis. impor) dengan media yang dihasilkannya.
    pub async fn set_media(&self, id: Uuid, media_id: Uuid) -> Result<(), ApiError> {
        let m = media_id.to_string();
        self.db.call(move |c| c.execute("UPDATE jobs SET media_id=?2 WHERE id=?1", params![id.to_string(), m])).await?;
        Ok(())
    }

    /// Mengambil job queued tertua secara atomik dan menandainya running.
    pub async fn claim_next(&self) -> Result<Option<Job>, ApiError> {
        let now = now_secs() as i64;
        let job = self
            .db
            .call(move |c| {
                c.query_row(
                    &format!(
                        "UPDATE jobs SET status='running', attempts=attempts+1, progress=0, error=NULL, updated_at=?1 \
                         WHERE id=(SELECT id FROM jobs WHERE status='queued' AND {KNOWN_KINDS} ORDER BY created_at, rowid LIMIT 1) RETURNING {COLS}"
                    ),
                    [now],
                    row_to_job,
                )
                .optional()
            })
            .await?;
        if let Some(j) = &job {
            self.emit(j);
        }
        Ok(job)
    }

    pub fn register(&self, job: &Job) -> CancellationToken {
        let token = CancellationToken::new();
        self.running.lock().unwrap_or_else(|p| p.into_inner()).insert(job.id, (job.media_id, token.clone()));
        token
    }

    pub fn unregister(&self, id: Uuid) {
        self.running.lock().unwrap_or_else(|p| p.into_inner()).remove(&id);
        self.last_progress.lock().unwrap_or_else(|p| p.into_inner()).remove(&id);
    }

    /// Menyimpan progres hanya bila berubah >= 1% agar DB dan SSE tidak dibanjiri.
    pub async fn set_progress(&self, id: Uuid, progress: f64) {
        let p = progress.clamp(0.0, 1.0);
        {
            let mut last = self.last_progress.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(prev) = last.get(&id) {
                if (p - prev).abs() < 0.01 {
                    return;
                }
            }
            last.insert(id, p);
        }
        let now = now_secs() as i64;
        let _ = self.db.call(move |c| c.execute("UPDATE jobs SET progress=?2, updated_at=?3 WHERE id=?1 AND status='running'", params![id.to_string(), p, now])).await;
        if let Ok(Some(j)) = self.get(id).await {
            self.emit(&j);
        }
    }

    pub async fn finish(&self, id: Uuid, status: JobStatus, error: Option<String>) -> Result<(), ApiError> {
        let now = now_secs() as i64;
        let progress = if status == JobStatus::Succeeded { 1.0 } else { 0.0 };
        self.db
            .call(move |c| {
                c.execute(
                    "UPDATE jobs SET status=?2, error=?3, progress=CASE WHEN ?2='succeeded' THEN 1.0 WHEN ?2='failed' THEN progress ELSE ?4 END, updated_at=?5 WHERE id=?1",
                    params![id.to_string(), status.as_str(), error, progress, now],
                )
            })
            .await?;
        if let Some(j) = self.get(id).await? {
            self.emit(&j);
        }
        Ok(())
    }

    pub async fn cancel(&self, id: Uuid) -> Result<Job, ApiError> {
        let now = now_secs() as i64;
        let changed = self
            .db
            .call(move |c| c.execute(&format!("UPDATE jobs SET status='cancelled', updated_at=?2 WHERE id=?1 AND status='queued' AND {KNOWN_KINDS}"), params![id.to_string(), now]))
            .await?;
        if changed == 0 {
            if let Some((_, t)) = self.running.lock().unwrap_or_else(|p| p.into_inner()).get(&id) {
                t.cancel(); // worker yang menandai 'cancelled' setelah proses berhenti
            }
        }
        let job = self.get(id).await?.ok_or(ApiError::NotFound)?;
        if changed > 0 {
            self.emit(&job);
        }
        if !matches!(job.status, JobStatus::Queued | JobStatus::Running | JobStatus::Cancelled) {
            return Err(ApiError::Conflict("Job sudah selesai dan tidak dapat dibatalkan".into()));
        }
        Ok(job)
    }

    pub async fn retry(&self, id: Uuid) -> Result<Job, ApiError> {
        let now = now_secs() as i64;
        // Satu transaksi di koneksi yang sama, seperti `enqueue_with`: cek status, cek dedupe,
        // lalu ubah. Retry tidak boleh melewati dedupe enqueue — bila job lain dengan jenis+media
        // yang sama sudah aktif (queued/running), mengantrekan job lama ini akan menjalankan dua
        // job yang sama bersamaan. Kriterianya persis `enqueue_with`: job bermedia menurut
        // medianya, job tanpa media (impor URL) menurut parameternya — jadi retry impor satu URL
        // tidak terhalang impor URL lain yang sedang aktif, dan job tanpa media tanpa parameter
        // (NULL IS NULL) tetap dianggap sama.
        let outcome = self
            .db
            .call(move |c| {
                let tx = c.transaction()?;
                let Some(job) = tx.query_row(&format!("SELECT {COLS} FROM jobs WHERE id=?1 AND {KNOWN_KINDS}"), [id.to_string()], row_to_job).optional()? else {
                    return Ok(Err(ApiError::NotFound));
                };
                if !matches!(job.status, JobStatus::Failed | JobStatus::Cancelled) {
                    return Ok(Err(ApiError::Conflict("Hanya job gagal atau dibatalkan yang dapat diulang".into())));
                }
                let active: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM jobs WHERE id<>?1 AND kind=?2 AND status IN ('queued','running') AND \
                     ((?3 IS NOT NULL AND media_id=?3) OR (?3 IS NULL AND media_id IS NULL AND params IS (SELECT params FROM jobs WHERE id=?1))))",
                    params![id.to_string(), job.kind.as_str(), job.media_id.map(|m| m.to_string())],
                    |r| r.get(0),
                )?;
                if active {
                    return Ok(Err(ApiError::Conflict("Job yang sama sedang aktif. Tunggu selesai atau batalkan dulu.".into())));
                }
                tx.execute("UPDATE jobs SET status='queued', progress=0, error=NULL, updated_at=?2 WHERE id=?1 AND status IN ('failed','cancelled')", params![id.to_string(), now])?;
                let job = tx.query_row(&format!("SELECT {COLS} FROM jobs WHERE id=?1"), [id.to_string()], row_to_job)?;
                tx.commit()?;
                Ok(Ok(job))
            })
            .await?;
        let job = outcome?;
        self.emit(&job);
        self.wake.notify_one();
        Ok(job)
    }

    async fn delete_where_status(&self, id: Uuid, statuses: &'static str) -> Result<bool, ApiError> {
        let changed = self
            .db
            .call(move |c| {
                c.execute(
                    &format!("DELETE FROM jobs WHERE id=?1 AND status IN ({statuses}) AND {KNOWN_KINDS}"),
                    [id.to_string()],
                )
            })
            .await?;
        if changed > 0 {
            self.emit_deleted(id);
            return Ok(true);
        }
        Ok(false)
    }

    /// Hapus satu baris job dari Antrean (digabung v0.14.0). Ini hanya menghapus riwayat
    /// pekerjaan: media, berkas, transkrip, terjemahan, playback, dan riwayat
    /// provider attempts tidak disentuh.
    ///
    /// Job terminal dan queued dihapus dengan DELETE bersyarat status+jenis
    /// dikenal, sehingga race dengan claim/retry mempunyai tepat satu pemenang.
    /// Job running dibatalkan lalu ditunggu sampai worker unregister dan status
    /// akhir terminal; baris tidak pernah dihapus sebelum cleanup runner selesai.
    /// Bila worker tidak berhenti dalam batas, hasilnya konflik dan baris tetap ada.
    pub async fn delete(&self, id: Uuid) -> Result<(), ApiError> {
        self.delete_expected(id, None).await
    }

    /// `expected` adalah status yang dilihat pengguna saat memilih tombol.
    /// Permintaan **Hapus riwayat** (terminal) tidak boleh berubah menjadi
    /// penghapusan job aktif bila retry menang race; permintaan aktif boleh
    /// mengikuti queued -> running -> terminal karena memang **Batalkan & hapus**.
    pub async fn delete_expected(&self, id: Uuid, expected: Option<JobStatus>) -> Result<(), ApiError> {
        self.delete_with_timeout_expected(id, Duration::from_secs(30), expected).await
    }

    pub async fn delete_with_timeout(&self, id: Uuid, timeout: Duration) -> Result<(), ApiError> {
        self.delete_with_timeout_expected(id, timeout, None).await
    }

    async fn delete_with_timeout_expected(&self, id: Uuid, timeout: Duration, expected: Option<JobStatus>) -> Result<(), ApiError> {
        let Some(job) = self.get(id).await? else {
            return Err(ApiError::NotFound);
        };
        if matches!(expected, Some(JobStatus::Succeeded | JobStatus::Failed | JobStatus::Cancelled))
            && matches!(job.status, JobStatus::Queued | JobStatus::Running)
        {
            return Err(ApiError::Conflict(
                "Job baru saja diulang; baris aktif tidak dihapus".into(),
            ));
        }
        match job.status {
            JobStatus::Succeeded | JobStatus::Failed | JobStatus::Cancelled => {
                if self.delete_where_status(id, "'succeeded','failed','cancelled'").await? {
                    return Ok(());
                }
                // Retry/delete lain menang race sesudah status dibaca. Jangan
                // menghapus job yang baru aktif oleh permintaan riwayat lama.
                return match self.get(id).await? {
                    None => Err(ApiError::NotFound),
                    Some(_) => Err(ApiError::Conflict(
                        "Job baru saja berubah atau diulang; muat ulang Antrean sebelum menghapus".into(),
                    )),
                };
            }
            JobStatus::Queued => {
                if self.delete_where_status(id, "'queued'").await? {
                    return Ok(());
                }
                match self.get(id).await? {
                    None => return Err(ApiError::NotFound),
                    Some(j) if matches!(j.status, JobStatus::Succeeded | JobStatus::Failed | JobStatus::Cancelled) => {
                        if self.delete_where_status(id, "'succeeded','failed','cancelled'").await? {
                            return Ok(());
                        }
                        return Err(ApiError::Conflict(
                            "Job baru saja berubah atau diulang; muat ulang Antrean sebelum menghapus".into(),
                        ));
                    }
                    Some(j) if j.status == JobStatus::Queued => {
                        return Err(ApiError::Conflict(
                            "Job baru saja berubah; muat ulang Antrean sebelum menghapus".into(),
                        ));
                    }
                    Some(_) => {}
                }
            }
            JobStatus::Running => {}
        }

        // Jalur running (termasuk queued yang baru diklaim worker): picu cancel,
        // lalu tunggu registrasi worker hilang DAN status terminal. Keduanya
        // perlu: finish() menulis status sebelum unregister(), sedangkan claim
        // dapat mendahului register() sesaat.
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if let Some((_, token)) = self.running.lock().unwrap_or_else(|p| p.into_inner()).get(&id) {
                token.cancel();
            }
            let registered = self.running.lock().unwrap_or_else(|p| p.into_inner()).contains_key(&id);
            let current = self.get(id).await?;
            let Some(current) = current else {
                return Err(ApiError::NotFound);
            };
            if !registered && matches!(current.status, JobStatus::Succeeded | JobStatus::Failed | JobStatus::Cancelled) {
                if self.delete_where_status(id, "'succeeded','failed','cancelled'").await? {
                    return Ok(());
                }
                return match self.get(id).await? {
                    None => Err(ApiError::NotFound),
                    Some(_) => Err(ApiError::Conflict(
                        "Job baru saja diulang; baris aktif tidak dihapus".into(),
                    )),
                };
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(ApiError::Conflict(
                    "Pekerjaan belum berhenti, jadi belum dapat dihapus dari Antrean. Coba lagi sesudah statusnya berubah.".into(),
                ));
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    /// Dipakai saat media dihapus: hentikan job berjalan, tunggu selesai, hapus barisnya.
    pub async fn purge_media(&self, media_id: Uuid) -> Result<(), ApiError> {
        let tokens: Vec<CancellationToken> = self
            .running
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .filter(|(m, _)| *m == Some(media_id))
            .map(|(_, t)| t.clone())
            .collect();
        for t in &tokens {
            t.cancel();
        }
        for _ in 0..50 {
            let busy = self.running.lock().unwrap_or_else(|p| p.into_inner()).values().any(|(m, _)| *m == Some(media_id));
            if !busy {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let m = media_id.to_string();
        self.db.call(move |c| c.execute("DELETE FROM jobs WHERE media_id=?1", [m])).await?;
        Ok(())
    }

    /// Hentikan job berjalan jenis tertentu untuk satu media dan hapus yang masih antre
    /// (mis. terjemahan saat transkrip sumbernya dihapus).
    pub async fn purge_media_kind(&self, media_id: Uuid, kind: JobKind) -> Result<(), ApiError> {
        let candidates: Vec<(Uuid, CancellationToken)> = self
            .running
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|(_, (m, _))| *m == Some(media_id))
            .map(|(id, (_, t))| (*id, t.clone()))
            .collect();
        let mut stopped = Vec::new();
        for (id, token) in candidates {
            if matches!(self.get(id).await?, Some(j) if j.kind == kind) {
                token.cancel();
                stopped.push(id);
            }
        }
        for _ in 0..50 {
            let busy = {
                let running = self.running.lock().unwrap_or_else(|p| p.into_inner());
                stopped.iter().any(|id| running.contains_key(id))
            };
            if !busy {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let (m, k) = (media_id.to_string(), kind.as_str());
        self.db.call(move |c| c.execute("DELETE FROM jobs WHERE media_id=?1 AND kind=?2 AND status='queued'", params![m, k])).await?;
        Ok(())
    }
}
