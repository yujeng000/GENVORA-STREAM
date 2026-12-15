# GenVora-Cloud

Modul cloud mandiri GenVora-Stream. Provider pertama: **TeraBox**, dengan
dua jalur yang berdiri sendiri. Jalur utama v1.0.0 adalah **unduhan
terbantu resmi yang gratis**: Anda membuka tautannya di situs TeraBox,
login dan mengunduh videonya sendiri di sana, lalu modul menjemput berkas
baru itu dari folder unduhan Anda ke Pustaka. Jalur kedua adalah adapter
**Open Platform resmi** untuk operator yang kelak punya kredensial
aplikasi sah. Versi modul mandiri ada di `manifest.json` (sekarang 1.0.0,
protokol 1; sistem GenVora-Stream tetap 0.10.0); kontrak dengan Core ada
di `PROTOCOL.md`.

**Status jujur: unduhan terbantu teruji lokal dengan fixture dan FFprobe
nyata, tetapi belum dibuktikan dengan akun/tautan TeraBox nyata** — bagian
itu memang tindakan Anda di browser, dan tidak ada test di sini yang
menyentuh situsnya. Login, metadata, dan unduhan Open Platform nyata juga
**BELUM terverifikasi**: API dan OAuth resminya ada, namun kredensial
aplikasinya tergerbang pengajuan dan proyek ini belum memilikinya. Tanpa
kredensial itu jalur Open Platform nonaktif (`unconfigured`) dan tidak
membuat panggilan jaringan, tetapi unduhan terbantu tetap bekerja. Tidak
ada login palsu di jalur mana pun. Semua test memakai mock/fixture lokal
berlabel jelas yang tidak bisa diaktifkan sebagai fitur produksi.

## Unduhan terbantu (jalur utama)

1. Tempel tautan berbagi `https://www.terabox.com/s/1...` — atau tautan
   `/s/1...` dari domain berbagi yang dikenali di bawah — di panel cloud dan
   mulai sesi. Modul memvalidasi bentuk tautannya secara ketat lalu
   membuangnya: URL tidak di-fetch, disimpan, atau dilog, dan domain berbagi
   selain situs resmi tidak pernah dihubungi atau di-resolve DNS-nya.
2. Buka tautan resmi yang ditampilkan, di tab baru. Login, kode ekstraksi
   bila diminta, dan klik unduh semuanya Anda lakukan sendiri di situs
   TeraBox. GenVora tidak pernah melihat password, cookie, atau token
   sesi Anda, dan tidak melewati autentikasi, kuota, atau kontrol akses
   apa pun — unduhan yang tidak diizinkan situsnya untuk akun Anda juga
   tidak bisa diambil jalur ini.
3. Selagi sesi berjalan, modul memeriksa folder unduhan Anda hanya saat
   halaman menanyakan status, ditambah cek ringan tanpa FFprobe sesaat
   sebelum impor dimulai (tidak ada pengawas latar; batal/selesai tidak
   memeriksa folder). Berkas video baru
   yang selesai dan stabil diperiksa FFprobe lokal, lalu diimpor ke
   Pustaka: satu berkas langsung, beberapa berkas Anda pilih dulu.
   Transkripsi/terjemahan otomatis mengikuti pilihan Anda di panel dan
   mesin lokal yang benar-benar berjalan; terjemahan tentu butuh berkasnya
   terunduh dulu.
4. Berkas asli di folder unduhan dihapus hanya sesudah videonya dipastikan
   masuk Pustaka dan hanya bila berkasnya masih persis yang diimpor (lewat
   karantina nama acak yang diverifikasi lagi), jadi tidak ada dobel. Bila
   impor gagal berkas asli utuh; bila berkas di folder unduhan berubah
   sejak diimpor, ia ditinggalkan dengan pesan; bila sudah hilang dianggap
   selesai, sedangkan kesalahan filesystem lain dilaporkan dan dapat
   dicoba lagi, bukan diam-diam dianggap beres.

**Domain berbagi yang dikenali (hanya unduhan terbantu, hanya sintaktis).**
Hostname persis berikut diterima, tanpa wildcard, subdomain lain, atau
pencocokan akhiran:

```text
terabox.com, www.terabox.com, terasharelink.com, www.terasharelink.com,
1024terabox.com, www.1024terabox.com, 1024tera.com, www.1024tera.com,
teraboxapp.com, www.teraboxapp.com, terabox.app, www.terabox.app,
teraboxshare.com, www.teraboxshare.com, terafileshare.com,
www.terafileshare.com, terasharefile.com, www.terasharefile.com,
freeterabox.com, www.freeterabox.com, teraboxlink.com, www.teraboxlink.com
```

Hanya `www.terabox.com` yang resmi terdokumentasi; host lain **tidak
diklaim resmi**. Audit teknis 15 Desember 2026 menemukan sidik jari operator
yang sama untuk mereka (batch registrasi Key-Systems, DNS Route 53, blok IP
dan netblock Flextech, header dan redirect yang sama; `teraboxlink.com`
anomali pada registrarnya), dari data publik agregator bertanggal, bukan
pernyataan TeraBox/Flextech dan bukan bukti kepemilikan hukum. Karena itu
GenVora tidak pernah menghubungi, me-resolve, atau membuka host berbagi itu
dan tidak menyuruh login di sana: hanya kode `/s/1...` yang lolos validasi
diambil dan URL-nya dibangun ulang di `https://www.terabox.com/s/1...`.
Kode yang tidak dikenal, kedaluwarsa, atau terhapus gagal di situs resmi;
kesetaraan kode nyata lintas domain belum terverifikasi, karena tidak ada
tautan berbagi nyata yang diuji di sini. Jalur Open Platform tidak ikut
dilonggarkan dan tetap hanya `www.terabox.com`.

Folder unduhan adalah konfigurasi operator, bukan isian UI:
`GENVORA_CLOUD_DOWNLOADS_DIR` bila diset, selain itu folder unduhan XDG
(`~/.config/user-dirs.dirs`, di-parse tanpa shell), selain itu
`~/Downloads`. Folder harus sudah ada, absolut, dapat dibaca/ditulis, dan
bukan folder sistem atau data modul (pohon sistem seperti `/etc`, `/usr`,
`/var`, `/opt`, `/root` ditolak; `/tmp`, `/var/tmp`, rumah pengguna
sendiri, dan disk terpasang seperti `/mnt/...` tetap boleh); folder eksplisit yang salah dilaporkan
apa adanya, bukan diganti diam-diam. Tanpa folder yang sah atau tanpa
FFprobe di PATH, capabilities menyatakan unduhan terbantu nonaktif beserta
alasannya dan modul tetap hidup. Pastikan folder itu sama dengan folder
unduhan browser Anda.

Keterbatasan yang disadari:

- **Hanya berkas baru sesudah sesi dimulai.** Baseline identitas folder
  diambil saat sesi mulai, jadi video yang sudah ada (atau unduhan yang
  sudah berjalan sebelumnya) sengaja diabaikan; unduh ulang di dalam sesi
  atau impor berkas itu lewat upload biasa. Satu sesi aktif, TTL menunggu
  2 jam, dan restart modul mengakhiri sesi.
- Tidak ada persen unduhan dan tidak ada streaming: modul hanya melihat
  berkas sebagian browser (`.crdownload`, `.part`, dan sejenisnya), yang
  menahan impor sampai selesai. Berkas sebagian baru lain di folder yang
  sama ikut menahan, dan video baru lain yang muncul selama sesi bisa ikut
  menjadi kandidat untuk dipilih.
- MP4/MOV/M4V/MKV/WebM nonrekursif saja, dalam batas ukuran/durasi
  GenVora. Berkas yang ditulis browser langsung tanpa berkas sebagian dan
  berhenti tumbuh lebih lama dari jeda stabil (bawaan 3 detik) bisa
  terlihat selesai sebelum waktunya; FFprobe Core tetap memeriksa isinya
  lagi saat impor.
- Banyak berkas baru diperiksa FFprobe bertahap (paling banyak 4 probe
  baru per polling, di luar lock) dan berkas stabil yang sedang/menunggu
  diprobe menahan impor otomatis sampai jelas. Probe yang timeout atau
  gagal jalan dicoba lagi dengan backoff 5–60 detik selama sesi hidup,
  bukan ditolak permanen; selama backoff berkas itu bukan kandidat dan
  tidak menahan kandidat lain.
- Selama impor berjalan ada dua salinan di disk (salinan aman di `tmp/`
  modul, sumber belum disentuh), jadi ruang bebas harus cukup. Job impor
  yang mengantre lebih lama dari TTL sesi akan gagal dengan berkas asli
  utuh, dan sesinya perlu dimulai lagi.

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
- Validator tautan ketat. Open Platform: hanya
  `https://www.terabox.com/s/1<code>` (termasuk `1-xxx`). Unduhan terbantu:
  bentuk yang sama pada hostname berbagi persis di atas, lalu dikanonisasi
  ke `www.terabox.com` tanpa menghubungi host masukan. Userinfo (termasuk
  kosong), port eksplisit apa pun (termasuk `0` dan kosong), query/fragmen
  (termasuk `?`/`#` kosong), trailing dot, subdomain, lookalike, dan
  percent-encoding ditolak di kedua jalur. Batas
  charset/panjang/query/fragmen/port adalah keputusan defensif produk, bukan
  spesifikasi resmi. URL pengguna tidak pernah di-fetch.
- Unduhan terbantu di atas (`genvora_cloud/assisted.py`): sesi memori satu
  aktif, baseline identitas, pemeriksaan lazy nonrekursif, berkas sebagian
  menahan impor, stabil+tenang, FFprobe berbatas, lalu klaim salinan aman
  (`O_NOFOLLOW`, eksklusif, fsync) dan penghapusan sumber hanya sesudah
  Core memfinalisasi. Tanpa jaringan dan tanpa kredensial.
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
- **Tautan publik tanpa kode ekstraksi di Open Platform.** Dokumen menandai
  `pwd` dan `spd`/`sekey` wajib dan tidak menjelaskan alur tanpa kode,
  jadi kode ekstraksi diwajibkan di jalur itu. Di unduhan terbantu kode apa
  pun yang diminta situs Anda masukkan sendiri di sana; modul tidak
  menanyakannya.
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

Tanpa kredensial, unduhan terbantu tetap tersedia di panel cloud halaman
Streaming online selama folder unduhan sah dan FFprobe ada, dan status
Open Platform ditampilkan belum terkonfigurasi apa adanya. Opsional di
`.env` yang sama: `GENVORA_CLOUD_DOWNLOADS_DIR=/path/absolut` bila folder
unduhan browser bukan folder XDG/`~/Downloads`, dan
`GENVORA_CLOUD_ASSISTED_STABLE_SECS` (bawaan 3, dibatasi 0–60) untuk jeda
stabil+tenang. Menonaktifkan: kosongkan `GENVORA_CLOUD_URL` (atau isi
`off`) dan/atau hentikan modul; Core, Pustaka, dan job lain tidak rusak.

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
  state.json            {"current": ..., "previous": ..., "rolled_back_from": ...}
```

Item hasil resolve hanya di memori (TTL 30 menit), begitu juga sesi
unduhan terbantu (TTL menunggu 2 jam, tanpa URL di dalamnya). Cache tidak
dipakai untuk URL, URL bertanda tangan, atau token. `tmp/` dibersihkan per
operasi dan sisa lama dibersihkan saat modul start.

## Update dan rollback

Tanpa pengunduh online dan tanpa tanda tangan: update hanya dari direktori
lokal operator, dan hanya seaman direktori itu. Satu pengecualian yang
sengaja: salinan terbundel repository yang lebih baru dipasang dan
diaktifkan sekali oleh `scripts/cloud.sh` (dengan health check yang sama),
supaya memperbarui GenVora tidak diam-diam terus menjalankan modul lama.
Direktori versi itu yang sudah ada tidak disamakan dengan rollback: staging
yang selesai disalin tetapi belum sempat aktif divalidasi (manifest, isi
persis kandidat, health check) lalu dilanjutkan aktivasinya, atau
dilaporkan bila isinya berbeda/rusak dengan modul lama tetap aktif; sisa
`.staging-*` yang terputus dilaporkan di `status`. Yang dihormati hanya
rollback yang tercatat (`rolled_back_from` di `state.json`, atau `previous`
yang sama untuk state lama), dan bundel yang lebih lama tidak pernah
menurunkan versi. Kandidat
divalidasi (manifest, protokol, berkas wajib, tanpa symlink), disalin ke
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

Mock lokal berlabel mock di `tests/mock_upstream.py` dan fixture folder
unduhan sementara di `tests/test_assisted.py` (termasuk satu test FFprobe
sungguhan atas video fixture ffmpeg bila keduanya ada, probe suntikan
berlabel jelas untuk unit lain); tidak ada jaringan luar, akun, atau konten
TeraBox.
