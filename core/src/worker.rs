//! Pekerja latar belakang yang menjalankan job dari antrean.
use crate::{
    jobs::{Job, JobKind, JobStatus},
    cloud, importer,
    transcode::{self, RunError},
    dubbing, transcribe, translate,
    SharedState,
};
use std::time::Duration;

pub fn spawn_workers(state: SharedState) {
    for n in 0..state.config.job_concurrency {
        let st = state.clone();
        tokio::spawn(async move {
            tracing::info!("worker {n} siap");
            loop {
                match st.jobs.claim_next().await {
                    Ok(Some(job)) => run_job(&st, job).await,
                    Ok(None) => st.jobs.wait_for_work().await,
                    Err(e) => {
                        tracing::error!("worker gagal mengambil job: {e:?}");
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                }
            }
        });
    }
}

async fn run_job(st: &SharedState, job: Job) {
    let token = st.jobs.register(&job);
    let result = match job.kind {
        JobKind::PreparePlayback => transcode::run(st, &job, token).await,
        JobKind::Transcribe => transcribe::run(st, &job, token).await,
        JobKind::ImportUrl => importer::run(st, &job, token).await,
        JobKind::Translate => translate::run(st, &job, token).await,
        JobKind::Dub => dubbing::run(st, &job, token).await,
        JobKind::ImportCloud => cloud::run(st, &job, token).await,
    };
    let (status, error) = match result {
        Ok(()) => (JobStatus::Succeeded, None),
        Err(RunError::Cancelled) => (JobStatus::Cancelled, None),
        Err(RunError::Failed(msg)) => {
            tracing::warn!(job = %job.id, "job gagal: {msg}");
            (JobStatus::Failed, Some(msg))
        }
    };
    if let Err(e) = st.jobs.finish(job.id, status, error).await {
        tracing::error!("gagal menyimpan hasil job: {e:?}");
    }
    st.jobs.unregister(job.id);
}
