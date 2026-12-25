// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Job } from '../types';

const state = vi.hoisted(() => ({
  jobs: [] as Job[],
  remove: vi.fn(),
}));

vi.mock('../hooks/useJobs', () => ({
  useJobs: () => ({ jobs: state.jobs, live: true, cancel: vi.fn(), retry: vi.fn(), remove: state.remove }),
}));
vi.mock('../services/api', () => ({ api: { listMedia: vi.fn().mockResolvedValue([]), listJobPage: vi.fn() } }));

import { Queue } from './Queue';

const job = (o: Partial<Job>): Job => ({
  id: 'j1', kind: 'transcribe', media_id: null, status: 'succeeded', progress: 1, error: null,
  params: null, attempts: 1, created_at: 1, updated_at: 1, ...o,
});

afterEach(() => { cleanup(); vi.clearAllMocks(); });

describe('halaman Antrean: hapus dari antrean', () => {
  it('label per status, konfirmasi, dan baris tidak hilang sebelum backend sukses', async () => {
    state.jobs = [
      job({ id: 'done', status: 'succeeded', created_at: 5 }),
      job({ id: 'run', status: 'running', progress: 0.5, created_at: 4 }),
      job({ id: 'wait', status: 'queued', progress: 0, created_at: 3 }),
      job({ id: 'fail', status: 'failed', error: 'mesin mati', created_at: 2 }),
    ];
    let resolveRemove!: () => void;
    state.remove.mockImplementation(() => new Promise<void>((r) => { resolveRemove = r; }));
    render(<MemoryRouter><Queue /></MemoryRouter>);

    expect(screen.getAllByRole('button', { name: 'Hapus riwayat' })).toHaveLength(2);
    expect(screen.getAllByRole('button', { name: 'Batalkan & hapus' })).toHaveLength(2);
    expect(screen.getAllByRole('button', { name: 'Batalkan' })).toHaveLength(2);
    expect(screen.getByRole('button', { name: 'Ulangi' })).toBeTruthy();

    fireEvent.click(screen.getAllByRole('button', { name: 'Hapus riwayat' })[0]);
    expect(screen.getByText(/Video di Pustaka tidak ikut dihapus/)).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Ya, hapus' }));
    expect(state.remove).toHaveBeenCalledWith('done', 'succeeded');
    expect(screen.getByRole('button', { name: 'Menghapus…' })).toBeTruthy();
    expect(document.querySelectorAll('.rows-jobs li')).toHaveLength(4); // tidak optimistic
    resolveRemove();
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Menghapus…' })).toBeNull());
  });

  it('error backend ditampilkan dan konfirmasi tetap dapat dibatalkan', async () => {
    state.jobs = [job({ id: 'run', status: 'running', progress: 0.2 })];
    state.remove.mockRejectedValue(new Error('Pekerjaan belum berhenti'));
    render(<MemoryRouter><Queue /></MemoryRouter>);
    fireEvent.click(screen.getByRole('button', { name: 'Batalkan & hapus' }));
    expect(screen.getByText(/Batalkan pekerjaan ini dan hapus dari Antrean/)).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Ya, hapus' }));
    expect(await screen.findByRole('alert')).toHaveProperty('textContent', 'Pekerjaan belum berhenti');
    fireEvent.click(screen.getByRole('button', { name: 'Batal' }));
    expect(screen.getByRole('button', { name: 'Batalkan & hapus' })).toBeTruthy();
  });
});
