mod common;
use axum::{body::Body, http::{Request, StatusCode}};
use common::*;

/// Monitoring: sampel pertama jujur null untuk persen/laju, total nyata bila
/// /proc terbaca, dan tidak ada nama proses asing/path pribadi.
#[tokio::test]
async fn system_resources_first_sample_is_honest() {
    let e = env().await;
    let (s, _, b) = send(&e.app, get("/api/system/resources")).await;
    assert_eq!(s, StatusCode::OK);
    let v = as_json(&b);
    assert!(v["sample_interval_ms"].is_null(), "{v}");
    assert!(v["cpu"]["percent"].is_null(), "sampel pertama bukan 0%: {v}");
    assert!(v["network"]["rx_bytes_per_sec"].is_null());
    for key in ["cpu", "memory", "gpu", "disk", "network", "modules"] {
        assert!(v.get(key).is_some(), "kunci {key} hilang: {v}");
    }
    let modules = v["modules"].as_array().unwrap();
    assert!(modules.iter().any(|m| m["id"] == "application" && m["pid"].as_u64().unwrap_or(0) > 0), "{v}");
    assert!(modules.iter().all(|m| m["cpu_percent"].is_null()), "CPU modul butuh dua sampel: {v}");
    let text = String::from_utf8_lossy(&b);
    assert!(!text.contains("/home/") && !text.contains("cmdline"), "tidak boleh ada path pribadi: {text}");
    if std::path::Path::new("/proc/meminfo").exists() {
        assert!(v["memory"]["total_bytes"].as_u64().unwrap_or(0) > 0, "{v}");
        assert!(v["disk"]["total_bytes"].as_u64().unwrap_or(0) > 0, "{v}");
    }
}

/// Thumbnail: frame asli JPEG, ter-cache, ikut terhapus bersama media;
/// media tidak ada -> 404.
#[tokio::test]
async fn thumbnail_is_real_frame_cached_and_deleted_with_media() {
    if !ffmpeg_ok() {
        return eprintln!("ffmpeg tidak ada, dilewati");
    }
    let e = env().await;
    let video = make_clip(&e.dir.join("fx"), "thumb.mp4", 3, true);
    let (s, rec) = upload(&e.app, "thumb.mp4", &video).await;
    assert_eq!(s, StatusCode::CREATED, "{rec}");
    let id = rec["id"].as_str().unwrap().to_string();

    let (s, h, b) = send(&e.app, get(&format!("/api/media/{id}/thumbnail"))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h["content-type"], "image/jpeg");
    assert!(b.len() > 100 && b[..3] == [0xFF, 0xD8, 0xFF], "harus JPEG frame asli, {} byte", b.len());
    let cache = e.dir.join("storage/thumbnails").join(format!("{id}.jpg"));
    assert!(cache.is_file(), "thumbnail harus ter-cache di storage");
    assert_eq!(std::fs::read(&cache).unwrap(), b);

    // Permintaan kedua menyajikan cache yang sama.
    let (s2, _, b2) = send(&e.app, get(&format!("/api/media/{id}/thumbnail"))).await;
    assert_eq!((s2, b2), (StatusCode::OK, b));

    // Hapus media -> thumbnail ikut hilang dan endpoint 404.
    let (s, _, _) = send(&e.app, Request::delete(format!("/api/media/{id}")).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(!cache.exists(), "thumbnail harus ikut terhapus bersama media");
    assert_eq!(send(&e.app, get(&format!("/api/media/{id}/thumbnail"))).await.0, StatusCode::NOT_FOUND);
}

/// Video rusak/tidak terbaca frame-nya -> 404 jujur, bukan gambar pengganti.
#[tokio::test]
async fn thumbnail_failure_is_404_not_stock_image() {
    if !ffmpeg_ok() {
        return;
    }
    let e = env().await;
    let video = make_clip(&e.dir.join("fx"), "rusak.mp4", 2, true);
    let (_, rec) = upload(&e.app, "rusak.mp4", &video).await;
    let id = rec["id"].as_str().unwrap().to_string();
    // Rusak berkas aslinya sesudah terdaftar (simulasi video lama yang rusak).
    let original = e.dir.join("storage/uploads").join(&id).join("original.mp4");
    std::fs::write(&original, b"bukan video sama sekali").unwrap();
    let (s, _, _) = send(&e.app, get(&format!("/api/media/{id}/thumbnail"))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert!(!e.dir.join("storage/thumbnails").join(format!("{id}.jpg")).exists());
}
