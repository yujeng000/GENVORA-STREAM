# GenVora-Cloud

Modul cloud mandiri GenVora-Stream. Provider pertama: **TeraBox lewat Open
Platform resmi saja**. Versi modul mandiri ada di `manifest.json` (sekarang
0.1.0, protokol 1); kontrak dengan Core ada di `PROTOCOL.md`.

**Status jujur: modul dan integrasi Core selesai dan teruji lokal, tetapi
login, metadata, dan unduhan TeraBox nyata BELUM terverifikasi.** API dan
OAuth resmi TeraBox ada, namun kredensial aplikasinya tergerbang pengajuan
dan proyek ini belum memilikinya. Tanpa kredensial sah dari TeraBox, modul
nonaktif (`unconfigured`), tidak membuat panggilan jaringan, dan tidak ada
login palsu. Semua test memakai mock/fixture lokal berlabel jelas yang
tidak bisa diaktifkan sebagai fitur produksi.

## Sumber resmi

Diakses 15 Desember 2026:

- <https://www.terabox.com/integrations> — halaman integrasi resmi.
- <https://www.terabox.com/integrations/docs> — "TeraBox Open Platform
  Integration Document"; sumber semua endpoint dan parameter di modul ini.
- <https://www.terabox.com/integrations/contact-us?from=0> — formulir
  kontak integrasi, satu-satunya jalur publik yang ditemukan untuk
  mengajukan kredensial.
- <https://blog.terabox.com/terabox-december-2024-product-updates/> —
  pengumuman Open Platform (17 Desember 2024).
- <https://www.terabox.com/box-static/disk-system/html/wap_duty.html> —
  Terms of Service resmi (berlaku 28 April 2020).

## Cara mengajukan akses resmi

Menurut dokumen resmi, vendor menyediakan nama aplikasi, logo produk, dan
URL scheme Android/iOS, lalu mengajukan `client_id`, `client_secret`, dan
`private_secret`; `client_id` diperoleh lewat pengajuan terpisah. Tidak
ditemukan pendaftaran self-service, developer console, syarat kelayakan,
harga, SLA, jaminan persetujuan, developer agreement publik, atau SDK
resmi. Akses mungkin ditolak, berbayar, atau tidak cocok untuk aplikasi
lokal/open-source.

Peringatan model kredensial: `client_secret` dan `private_secret` adalah
rahasia server-side. Dokumen resmi tidak menjelaskan model kepemilikannya
untuk aplikasi lokal seperti GenVora. Rahasia itu **tidak pernah** boleh
masuk repo, ZIP, atau aplikasi yang didistribusikan. Menyimpannya di mesin
operator sendiri (di bawah) adalah keputusan operator yang sebaiknya
dikonfirmasi kepada TeraBox saat mengajukan akses.

## Yang diimplementasikan

- Worker Python 3.9+ stdlib murni, HTTP loopback, dijalankan operator;
  mati secara default tanpa `GENVORA_CLOUD_URL`. Crash modul tidak
  menjatuhkan Core.
- Validator tautan ketat: hanya `https://www.terabox.com/s/1<code>`
  (termasuk `1-xxx`). Batas charset/panjang/query/fragmen/port adalah
  keputusan defensif produk, bukan spesifikasi resmi. URL pengguna tidak
  pernah di-fetch.
- Login **device code** resmi (QR dipindai aplikasi TeraBox), polling
  sesuai interval layanan, refresh token, status/kedaluwarsa, logout lokal
  nyata. Dipilih karena tidak butuh iframe otorisasi, URL scheme native,
  atau callback publik, dan kode perangkat tidak meninggalkan modul. Mode
  authorization code tidak diimplementasikan; contoh `postMessage` resmi
  tidak memvalidasi origin dan tidak disalin.
- Resolve tautan berkode ekstraksi lewat `/openapi/share/verify`,
  `/openapi/api/shorturlinfo`, dan `/openapi/share/mediameta` pada
  `api_domain` dari `/oauth/tokeninfo`; tepat satu berkas video per tautan.
- Unduhan sementara lewat `/openapi/share/download` ke Pustaka (FFmpeg,
  Whisper, terjemahan, dan dubbing yang sudah ada lalu berlaku), dengan
  batas ukuran, timeout, pembatalan, dan pembersihan.
- Penyimpanan terpisah, log modul tanpa rahasia, versioning mandiri, dan
  update/rollback lokal teruji (di bawah).

## Yang sengaja tidak diimplementasikan, dan kenapa

- **Streaming langsung.** M3U8 resmi terdokumentasi
  (`/openapi/share/streaming`), tetapi tanpa kredensial resmi jalur relay
  Core untuknya tidak bisa dibuktikan nyata, dan menambah permukaan yang
  tidak terverifikasi lebih buruk daripada tidak ada. Capabilities
  menyatakan `stream: false`. HTTP Range tidak terdokumentasi resmi dan
  tidak dipakai; unduhan terputus tidak dilanjutkan dari tengah.
- **Tautan publik tanpa kode ekstraksi.** Dokumen menandai `pwd` dan
  `spd`/`sekey` wajib dan tidak menjelaskan alur tanpa kode, jadi kode
  ekstraksi diwajibkan.
- **`/openapi/active`** tidak dipanggil otomatis: syarat dan akibatnya
  tidak dijelaskan selain `errno` 0 bila berhasil.
- **Drive pribadi, unggah, transfer, folder, banyak berkas.** Ruang lingkup
  path aplikasi di dokumen tidak konsisten dan tidak boleh diklaim memberi
  akses bebas ke seluruh drive; tahap ini hanya tautan berbagi satu video.
- **Revoke token.** Tidak terdokumentasi; logout hanya menghapus token
  lokal, bukan membuktikan pencabutan di server.

Ambiguitas dokumen yang ditangani konservatif (rincian di komentar
`genvora_cloud/api.py`): nama parameter token mengikuti tabel parameter
tiap endpoint, bukan contoh curl; aturan tanda tangan MD5 dibaca sebagai
nilai yang digabung garis bawah; OAuth dikirim multipart seperti contoh
`curl --form`; `fid_list` dikirim sebagai teks JSON array. Semuanya belum
terverifikasi terhadap layanan nyata dan mungkin perlu penyesuaian kecil di
adapter ini saja — bukan di Core — sesudah kredensial resmi ada.

## Pihak ketiga: semuanya ditolak

Dinilai 15 Desember 2026 dan tidak satu pun dipakai atau dijalankan:
yt-dlp dan rclone upstream tidak punya dukungan TeraBox; OpenList
(AGPL-3.0, driver tidak terbukti OAuth resmi), bclone (fork tidak resmi),
aioterabox dan seiya-npm/terabox-api (reverse engineering,
password/cookie), terabox-gateway (cookie manual lewat proxy pihak
ketiga), terabox-downloader (cookie manual), teraboxapi.com (hosted
berbayar, tautan dikirim ke pihak ketiga), dan CloudsLinker (cookie akun
ke layanan hosted). Tidak ada bypass autentikasi/kuota/akses, scraping,
endpoint tidak resmi, tempel cookie manual, atau password akun di modul
ini.

## Menjalankan

Modul mati secara default. Untuk menyalakannya:

```bash
# 1. Di .env backend (dan terminal modul, .env yang sama dibaca skrip):
#    GENVORA_CLOUD_URL=http://127.0.0.1:8780
#    Opsional tetapi disarankan, rahasia lokal acak Core<->modul:
#    GENVORA_CLOUD_TOKEN=<teks acak panjang buatan Anda sendiri>
# 2. Terminal lain:
./scripts/cloud.sh
# 3. Restart backend agar membaca GENVORA_CLOUD_URL.
```

Tanpa kredensial, panel cloud di halaman Streaming online menampilkan
status belum terkonfigurasi apa adanya. Menonaktifkan: kosongkan
`GENVORA_CLOUD_URL` (atau isi `off`) dan/atau hentikan modul; Core,
Pustaka, dan job lain tidak rusak.

### Kredensial operator (bila TeraBox memberikannya)

Tulis sendiri berkas ini; tidak ada form kredensial di UI dan isinya tidak
pernah ditampilkan frontend atau log:

```bash
mkdir -p storage/modules/genvora-cloud/data/credentials
chmod 700 storage/modules/genvora-cloud/data/credentials
# isi storage/modules/genvora-cloud/data/credentials/app.json:
# {"client_id": "...", "client_secret": "...", "private_secret": "..."}
chmod 600 storage/modules/genvora-cloud/data/credentials/app.json
```

Modul menolak berkas yang dapat dibaca pengguna lain. Token hasil login
disimpan `sessions/token.json` dengan izin 0600. Jujur soal batas: ini
perlindungan izin sistem operasi, bukan enkripsi at-rest; stdlib Python
tidak memberi enkripsi yang layak dan modul tidak mengarang kripto sendiri.
Cadangan `storage/` dengan demikian memuat kredensial dan token modul —
perlakukan cadangan itu sebagai rahasia.

## Penyimpanan

```text
storage/modules/genvora-cloud/
  data/
    config/  credentials/  sessions/  cache/  tmp/  logs/
  versions/<versi>/     salinan kode terpasang
  state.json            {"current": ..., "previous": ...}
```

Item hasil resolve hanya di memori (TTL 30 menit). Cache tidak dipakai
untuk URL, URL bertanda tangan, atau token. `tmp/` dibersihkan per operasi
dan sisa lama dibersihkan saat modul start.

## Update dan rollback

Tanpa pengunduh online dan tanpa tanda tangan: update hanya dari direktori
lokal operator, dan hanya seaman direktori itu. Kandidat divalidasi
(manifest, protokol, berkas wajib, tanpa symlink), disalin ke
`versions/<versi>/`, dijalankan sebentar untuk health + capabilities
dengan data sementara, baru diaktifkan secara atomik. Kegagalan
meninggalkan versi lama utuh. Data tidak disentuh; Core tidak dibangun
ulang, cukup restart modul.

```bash
python3 modules/genvora-cloud/manage.py --root storage/modules/genvora-cloud status
python3 modules/genvora-cloud/manage.py --root storage/modules/genvora-cloud update --from /path/genvora-cloud-baru
python3 modules/genvora-cloud/manage.py --root storage/modules/genvora-cloud rollback
```

Catatan: health check menjalankan kode kandidat di mesin Anda. Hanya
berikan direktori yang Anda percayai.

## Test

```bash
python3 -m unittest discover -s modules/genvora-cloud/tests
```

Mock lokal berlabel mock di `tests/mock_upstream.py`; tidak ada jaringan
luar, akun, atau konten TeraBox.
