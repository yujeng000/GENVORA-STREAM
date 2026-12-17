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
}

impl JobKind {
    pub fn as_str(self) -> &'static str {
        match self {
            JobKind::PreparePlayback => "prepare_playback",
            JobKind::Transcribe => "transcribe",
            JobKind::ImportUrl => "import_url",
            JobKind::Translate => "translate",
            JobKind::ImportCloud => "import_cloud",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "prepare_playback" => Some(JobKind::PreparePlayback),
            "transcribe" => Some(JobKind::Transcribe),
            "import_url" => Some(JobKind::ImportUrl),
            "translate" => Some(JobKind::Translate),
            "import_cloud" => Some(JobKind::ImportCloud),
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

const COLS: &str = "id, kind, media_id, status, progress, error, attempts, created_at, updated_at, params";

/// Jenis job yang dikenal versi ini. Storage bisa berisi baris dari cabang/versi lain
/// (mis. job versi lebih baru): baris seperti itu dilewati di semua jalur baca/antre dan
/// tidak diubah (kecuali ikut terhapus bila medianya sendiri dihapus), agar satu baris asing tidak menggagalkan daftar job
/// atau membuat worker mencoba menjalankan job yang tidak dikenalnya.
const KNOWN_KINDS: &str = "kind IN ('prepare_playback', 'transcribe', 'import_url', 'translate', 'import_cloud')";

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

pub struct JobManager {
    db: Db,
    events: broadcast::Sender<Job>,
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

    pub fn subscribe(&self) -> broadcast::Receiver<Job> {
        self.events.subscribe()
    }

    pub async fn wait_for_work(&self) {
        tokio::select! {
            _ = self.wake.notified() => {}
            _ = tokio::time::sleep(Duration::from_secs(5)) => {}
        }
    }

    fn emit(&self, job: &Job) {
        let _ = self.events.send(job.clone());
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
