# Protokol provider cloud v1

Kontrak HTTP antara GenVora-Stream Core dan satu modul cloud. Ini protokol
provider cloud **pertama** proyek ini, didefinisikan pada v0.10.0: sebelumnya
tidak ada "GenVora Provider SDK" atau "Module Manager" umum di repository
(yang ada adalah worker HTTP loopback Whisper/NLLB dan Provider Manager
v0.6 khusus terjemahan/TTS). Dokumen ini bukan SDK umum; ini satu protokol
HTTP terdokumentasi untuk satu modul, mengikuti pola worker yang sudah
terbukti di repo.

Core generik: ia tidak mengenal domain, format tautan, autentikasi, atau
adapter layanan apa pun. Nama provider yang tampil berasal dari respons
modul. Perubahan mekanisme layanan diperbaiki di modul tanpa mengubah Core
selama protokol ini tetap.

## Transport

- HTTP/1.0, hanya loopback, satu permintaan per koneksi. Modul dijalankan
  operator; Core tidak men-spawn-nya, jadi crash modul terisolasi.
- Header `Host`, bila ada, wajib loopback/localhost. POST wajib
  `Content-Type: application/json`, body maksimal 64 KB.
- Bila `GENVORA_CLOUD_TOKEN` diset di kedua sisi, setiap permintaan wajib
  membawa `Authorization: Bearer <token lokal>`. Itu rahasia lokal
  Core↔modul, bukan kunci layanan cloud.
- Core mendukung daftar protokol eksplisit (sekarang: 1) dan menolak yang
  lain dengan pesan jelas, serta menolak `data_root` yang tidak cocok
  dengan storage-nya.

## Error

Selalu `{"error": {"code", "message", "retryable"}}`. Pesan bahasa
Indonesia untuk pengguna, tanpa URL bertanda tangan, token, kode ekstraksi,
atau detail respons layanan luar.

Kode v1: `invalid_link`, `invalid_request`, `unsupported`,
`auth_unavailable`, `auth_required`, `auth_expired`,
`extraction_code_invalid`, `not_found_or_expired`, `too_large`, `timeout`,
`unavailable`, `invalid_response`, `cancelled`, `busy`.

## Endpoint

| Endpoint | Respons |
|---|---|
| `GET /health` | `{status, module, version, protocol, data_root}` |
| `GET /v1/capabilities` | `{provider, display_name, auth, resolve, metadata, stream, temp_download}` — kemampuan nyata saat ini, bukan target. `auth`: `device_code` atau `unavailable` |
| `GET /v1/auth/status` | `{state, expires_at, reason}` tanpa token/akun. `state`: `unconfigured`, `unavailable`, `signed_out`, `pending`, `signed_in`, `expired` |
| `POST /v1/auth/device/start` | `{qrcode, expires_at, interval_secs}`. Kode perangkat tidak pernah keluar modul |
| `POST /v1/auth/device/poll` | status auth; interval polling layanan dihormati modul |
| `POST /v1/auth/logout` | status auth sesudah token lokal dihapus |
| `POST /v1/resolve` `{url, extraction_code}` | item standar di bawah |
| `GET /v1/items/{item_id}` | item standar, atau `not_found_or_expired` |
| `POST /v1/items/{item_id}/download` `{operation_id, max_bytes}` | NDJSON `{"type":"progress","value":0..1}` lalu `{"type":"result","data":{relative_path,size_bytes,display_name}}` atau `{"type":"error","error":{...}}` |
| `POST /v1/operations/{operation_id}/cancel` | `{operation_id, state, progress}` |
| `GET /v1/operations/{operation_id}` | `{operation_id, state, progress}` |

Tidak ada endpoint stream pada v1 yang diimplementasikan GenVora-Cloud
0.1.0 (`stream: false`); lihat README modul untuk alasannya. Endpoint
login hanya ada karena alur resminya terdokumentasi; modul tanpa alur resmi
wajib menyatakan `auth: "unavailable"`, bukan membuat login palsu.

## Item standar

```json
{
  "item_id": "buram-dibuat-modul",
  "provider": "terabox",
  "metadata": {
    "title": "video.mp4", "size_bytes": 123, "duration_secs": 42,
    "width": 1280, "height": 720, "media_kind": "video"
  },
  "can_stream": false, "can_download": true, "expires_at": 1800000000
}
```

Field metadata yang tidak benar-benar diketahui bernilai `null`, tidak
dikarang. Item hanya hidup di memori modul dengan TTL; URL utuh, kode
ekstraksi, dan sesi tautan tidak ditulis ke disk/DB/log. Restart modul
membuat item kedaluwarsa dan pengguna resolve ulang — keterbatasan yang
disadari, lebih baik daripada menyimpan tautan sensitif.

## Unduhan dan kepercayaan

`relative_path` relatif terhadap `data/tmp/` modul; Core tidak menerima
path absolut. Core **tidak memercayai modul**: ia mengurung path sesudah
canonicalize, menuntut berkas reguler, membaca ukuran nyata dari
filesystem, memeriksa durasi hasil probe, lalu memasukkan berkas lewat
`finalize_upload` yang sama dengan upload (FFprobe isi, nama aman,
konversi/transkripsi otomatis). Menutup koneksi NDJSON membatalkan unduhan
dan membersihkan berkas sementara; endpoint cancel adalah jalur eksplisit
yang sama. URL unduhan layanan tidak pernah sampai ke Core atau frontend.
