import { FormEvent, useState } from 'react';
import { BotanicalBackdrop, Orb } from '../components/Orb';
import { useAuth } from '../hooks/useAuth';

export function Login() {
  const { login } = useAuth();
  const [password, setPassword] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function submit(e: FormEvent) {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await login(password);
    } catch (err) {
      setError((err as Error).message);
      setPassword('');
    } finally {
      setBusy(false);
    }
  }

  return (
    <main className="login">
      <BotanicalBackdrop />
      <form onSubmit={submit}>
        <Orb variant="small" />
        <h1>
          GenVora-<em>Stream</em>
        </h1>
        <p className="brand-tagline">AI Video • Transcribe • Translate</p>
        <p className="muted">Masukkan kata sandi untuk melanjutkan.</p>
        <label htmlFor="pw">Kata sandi</label>
        <input id="pw" type="password" autoComplete="current-password" autoFocus required value={password} onChange={(e) => setPassword(e.target.value)} />
        {error && (
          <p className="alert" role="alert">
            {error}
          </p>
        )}
        <button className="btn btn-primary" disabled={busy || !password}>
          {busy ? 'Memeriksa…' : 'Masuk'}
        </button>
      </form>
    </main>
  );
}
