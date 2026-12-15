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

Modul v1.0.0 menambah **unduhan terbantu** secara aditif pada protokol 1
yang sama: field capabilities dan endpoint baru, tanpa mengubah bentuk
lama. Core lama mengabaikan field barunya; Core baru membaca modul lama
tanpa field itu sebagai tidak mendukung unduhan terbantu.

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
`unavailable`, `invalid_response`, `cancelled`, `busy`, dan aditif untuk
unduhan terbantu: `assisted_unavailable`, `expired`, `not_ready`,
`already_claimed`.

## Endpoint

| Endpoint | Respons |
|---|---|
| `GET /health` | `{status, module, version, protocol, data_root}` |
| `GET /v1/capabilities` | `{provider, display_name, auth, resolve, metadata, stream, temp_download, assisted_download, downloads_dir, assisted_reason}` — kemampuan nyata saat ini, bukan target. `auth`: `device_code` atau `unavailable`. Tiga field terakhir aditif v1.0.0: `assisted_download` boolean, `downloads_dir` string atau `null` (folder sah tetap ditampilkan walau FFprobe hilang), `assisted_reason` alasan bahasa pengguna atau `null` |
| `GET /v1/auth/status` | `{state, expires_at, reason}` tanpa token/akun. `state`: `unconfigured`, `unavailable`, `signed_out`, `pending`, `signed_in`, `expired` |
| `POST /v1/auth/device/start` | `{qrcode, expires_at, interval_secs}`. Kode perangkat tidak pernah keluar modul |
| `POST /v1/auth/device/poll` | status auth; interval polling layanan dihormati modul |
| `POST /v1/auth/logout` | status auth sesudah token lokal dihapus |
| `POST /v1/resolve` `{url, extraction_code}` | item standar di bawah |
| `GET /v1/items/{item_id}` | item standar, atau `not_found_or_expired` |
| `POST /v1/items/{item_id}/download` `{operation_id, max_bytes}` | NDJSON `{"type":"progress","value":0..1}` lalu `{"type":"result","data":{relative_path,size_bytes,display_name}}` atau `{"type":"error","error":{...}}` |
| `POST /v1/operations/{operation_id}/cancel` | `{operation_id, state, progress}` |
| `GET /v1/operations/{operation_id}` | `{operation_id, state, progress}` |
| `POST /v1/assisted/sessions` `{url, max_bytes, max_duration_secs}` | sesi terbantu di bawah, dengan `open_url` kanonis hanya pada respons ini |
| `GET /v1/assisted/sessions/{session_id}` | sesi terbantu, `open_url: null`; satu-satunya pemeriksaan penuh folder (termasuk FFprobe berbatas anggaran), hanya selagi sesi aktif |
| `POST /v1/assisted/sessions/{session_id}/cancel` `{}` | sesi terbantu |
| `POST /v1/assisted/sessions/{session_id}/claim` `{candidate_id, operation_id, max_bytes}` | NDJSON progres yang sama seperti unduhan, lalu `result` `{relative_path, size_bytes, display_name}` atau `error` |
| `POST /v1/assisted/sessions/{session_id}/complete` `{operation_id}` | sesi terbantu `completed`, idempoten untuk operasi yang sama |
| `POST /v1/assisted/sessions/{session_id}/abort` `{operation_id}` | sesi terbantu sesudah klaim dilepas, tanpa memeriksa folder (`waiting` kosong bila klaim dilepas; status berikutnya yang memeriksa lagi); tanpa klaim adalah no-op |

Tidak ada endpoint untuk mengatur folder unduhan: folder itu konfigurasi
operator modul, bukan masukan permintaan. Tidak ada endpoint stream pada
v1 yang diimplementasikan GenVora-Cloud 1.0.0 (`stream: false`); lihat
README modul untuk alasannya. Endpoint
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

## Unduhan terbantu

Pengguna membuka tautan resmi dan mengunduh sendiri di browsernya; modul
tidak men-fetch tautan itu, tidak menerima cookie/password/token sesi, dan
hanya menjemput berkas baru dari folder unduhan operator. Host alias berbagi
yang didukung modul hanya dinilai sintaktis dan dikanonisasi ke situs resmi
tanpa pernah dihubungi atau di-resolve DNS-nya. Sesi persis:

```json
{
  "session_id": "buram-dibuat-modul", "state": "waiting",
  "open_url": null, "downloads_dir": "/home/pengguna/Downloads",
  "expires_at": 1800000000, "in_progress": 0,
  "candidates": [{"candidate_id": "buram", "name": "video.mp4",
                  "size_bytes": 123, "duration_secs": 12.5,
                  "width": 1280, "height": 720}],
  "message": null
}
```

`state`: `waiting`, `downloading`, `ready`, `choice_required`, `expired`,
`cancelled`, `claimed`, `completed`. `duration_secs` boleh `null` bila
FFprobe benar-benar tidak mengetahuinya. `message` menjelaskan hal yang
perlu diketahui pengguna (mis. berkas baru yang diabaikan dan alasannya),
bukan status rutin.

Semantiknya:

- Satu sesi aktif di memori, TTL menunggu 2 jam. Sesi baru menggantikan
  sesi yang masih menunggu (sesi lama menjadi `cancelled`), tetapi klaim
  yang sedang diimpor tidak pernah digantikan dan tidak kedaluwarsa di
  tengah impor; `complete`/`abort` yang mengakhirinya. Restart modul
  menghilangkan sesi. URL hanya divalidasi dan dikanonisasi saat sesi
  dibuat, lalu dibuang: tidak disimpan, tidak dilog.
- Baseline nama + identitas (dev, ino) diambil saat sesi mulai. Pemicu
  pemeriksaan folder persis tiga: baseline itu, pemeriksaan penuh
  nonrekursif saat status sesi aktif diminta, dan cek ringan tanpa FFprobe
  sebelum klaim baru; `cancel`/`complete`/`abort` tidak memeriksa folder
  dan tidak ada pengawas latar. Berkas lama, inode yang
  sama, hidden, symlink, direktori, dan ekstensi di luar
  mp4/mov/m4v/mkv/webm diabaikan. Berkas sebagian baru
  (`.crdownload`, `.part`, `.partial`, `.download`, `.opdownload`, `.tmp`)
  dihitung di `in_progress`, membuat status `downloading`, dan menahan
  `ready`; berkas final yang saudara `.part`-nya masih ada ikut ditahan.
  Tidak ada persen unduhan: modul tidak mengetahuinya.
- Kandidat wajib stabil dan tenang (bawaan 3 detik,
  `GENVORA_CLOUD_ASSISTED_STABLE_SECS` dibatasi 0–60), lolos FFprobe lokal
  tanpa shell (protokol `file` saja, timeout, output berbatas) sebagai
  container MP4/MOV/Matroska/WebM dengan video bukan cover art, dan berada
  dalam batas ukuran/durasi yang diberikan Core saat sesi dibuat.
- FFprobe berjalan di luar lock sesi dengan anggaran per polling (paling
  banyak 4 probe baru, probe baru tidak dimulai lagi sesudah 5 detik;
  hasilnya direvalidasi terhadap sesi dan potret berkas sebelum dipakai),
  jadi satu polling tidak pernah memprobe 32 berkas berurutan dan
  cancel/klaim tidak menunggu probe. Berkas stabil yang sedang diprobe,
  menunggu anggaran polling berikutnya, atau jatuh tempo dicoba lagi
  menahan `ready`. Kegagalan sementara (timeout, FFprobe tidak dapat
  dijalankan) tidak di-cache permanen: berkas itu sementara bukan kandidat
  dan tidak menahan kandidat lain, dicoba lagi dengan backoff 5–60 detik
  selama sesi hidup, dan dilaporkan di `message`; penolakan isi tetap
  di-cache per potret. Satu kandidat
  berarti `ready`, beberapa berarti `choice_required`.
- Klaim baru didahului cek ringan folder (scandir + stat, tanpa FFprobe)
  dan wajib `ready`/`choice_required`: berkas sebagian yang muncul
  sesudah polling terakhir atau berkas stabil yang belum diprobe menjawab
  `not_ready` yang dapat dicoba lagi, dan kandidat yang sudah tidak ada
  pada cek itu tidak pernah diklaim dari catatan lama.
  Pengulangan klaim yang sama tidak melewati gerbang itu. `claim` lalu
  menyalin kandidat terpilih ke `data/tmp/` dari fd `O_NOFOLLOW`
  yang identitas/ukuran/mtime-nya masih persis seperti yang diperiksa,
  berkas tujuan eksklusif, berbatas, dan di-fsync; **sumber belum
  disentuh**. Menutup koneksi NDJSON atau `abort` di tengah salinan
  membatalkannya dan membersihkan tmp. Klaim yang sama boleh diulang.
  Core tetap tidak memercayai hasilnya: kurungan tmp, ukuran nyata,
  FFprobe, dan finalisasi yang sama seperti upload.
- `complete` sesudah finalisasi berhasil menghapus sumber hanya bila
  identitas/ukuran/mtime-nya masih persis sama, lewat karantina atomik:
  rename ke nama acak tersembunyi di folder yang sama, verifikasi identitas
  lagi di sana, baru unlink, jadi berkas pengganti yang menyelinap di
  tengah jalan tidak ikut terhapus dan dikembalikan ke namanya bila nama
  itu masih bebas. Sumber yang berubah ditinggalkan dengan `message`
  (sesi tetap `completed`); hanya FileNotFound yang dianggap sumber sudah
  hilang dan selesai, kesalahan filesystem lain menjawab `unavailable`
  yang dapat dicoba lagi dengan klaim (dan karantina, bila sudah terbentuk)
  tetap utuh. `abort` menghapus tmp klaim, mengembalikan karantina bila
  ada, membiarkan sumber utuh, melepas klaim, dan tidak memeriksa folder.
  Selama impor berjalan ada dua salinan di disk; sesudah `complete` yang
  berhasil menghapus sumber tidak ada dobel.
