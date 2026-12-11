import { Link, useParams } from 'react-router-dom';

const INFO: Record<string, { title: string; v: string; text: string }> = {
  translation: { title: 'Terjemahan', v: 'v0.4', text: 'Terjemahan transkrip ke bahasa target dengan subtitle ganda. Saklarnya sudah bisa Anda atur sekarang.' },
  dubbing: { title: 'Dubbing AI', v: 'v0.5', text: 'Suara dubbing dari hasil terjemahan dan disinkronkan dengan video. Saklarnya sudah bisa Anda atur sekarang.' },
  providers: { title: 'Provider', v: 'v0.6', text: 'Pilihan layanan terjemahan dan TTS, termasuk yang berjalan lokal.' },
};

export function ComingSoon({ notFound }: { notFound?: boolean }) {
  const { name } = useParams();
  const info = name ? INFO[name] : undefined;
  if (notFound || !info) {
    return (
      <>
        <h1>Halaman tidak ditemukan</h1>
        <p className="lead">
          <Link to="/">Kembali ke beranda</Link>
        </p>
      </>
    );
  }
  return (
    <>
      <h1>{info.title}</h1>
      <p className="lead">{info.text}</p>
      <p className="muted">Direncanakan untuk {info.v}. Lihat roadmap di README.</p>
    </>
  );
}
