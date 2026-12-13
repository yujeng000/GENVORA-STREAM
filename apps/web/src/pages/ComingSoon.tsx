import { Link, useParams } from 'react-router-dom';

const INFO: Record<string, { title: string; v: string; text: string }> = {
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
