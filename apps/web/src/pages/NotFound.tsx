import { Link } from 'react-router-dom';

export function NotFound() {
  return (
    <>
      <h1>Halaman tidak ditemukan</h1>
      <p className="lead">
        <Link to="/">Kembali ke beranda</Link>
      </p>
    </>
  );
}
