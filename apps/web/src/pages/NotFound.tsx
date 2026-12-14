import { Link } from 'react-router-dom';
import { Orb } from '../components/Orb';

export function NotFound() {
  return (
    <section className="glass-panel not-found">
      <Orb variant="small" />
      <h1>Halaman tidak ditemukan</h1>
      <p className="lead">
        <Link to="/">Kembali ke beranda</Link>
      </p>
    </section>
  );
}
