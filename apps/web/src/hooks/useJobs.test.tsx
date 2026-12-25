// @vitest-environment jsdom
import { act, cleanup, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Job } from '../types';

const apiState = vi.hoisted(() => ({ listJobs: vi.fn(), deleteJob: vi.fn() }));
vi.mock('../services/api', () => ({
  api: apiState,
  ApiError: class ApiError extends Error { constructor(message: string, public status: number) { super(message); } },
}));

import { JobsProvider, useJobs } from './useJobs';
import { ApiError } from '../services/api';

const job: Job = {
  id: 'j1', kind: 'transcribe', media_id: 'm1', status: 'succeeded', progress: 1, error: null,
  params: null, attempts: 1, created_at: 1, updated_at: 1,
};

class FakeEventSource {
  static last: FakeEventSource;
  listeners = new Map<string, (e: MessageEvent) => void>();
  onopen: (() => void) | null = null;
  onerror: (() => void) | null = null;
  constructor() { FakeEventSource.last = this; }
  addEventListener(name: string, fn: (e: MessageEvent) => void) { this.listeners.set(name, fn); }
  emit(name: string, data: unknown) { this.listeners.get(name)?.({ data: JSON.stringify(data) } as MessageEvent); }
  close() {}
}

function Probe() {
  const { jobs, remove } = useJobs();
  return <div><span>{jobs.map((j) => j.id).join(',') || 'kosong'}</span>
    <button onClick={() => void remove('j1', 'succeeded')}>hapus</button></div>;
}

afterEach(() => { cleanup(); vi.clearAllMocks(); });

describe('useJobs hapus dari antrean', () => {
  it('event job_deleted menghapus konteks dan snapshot basi tidak menghidupkan lagi', async () => {
    vi.stubGlobal('EventSource', FakeEventSource);
    apiState.listJobs.mockResolvedValue([job]);
    render(<JobsProvider><Probe /></JobsProvider>);
    expect(await screen.findByText('j1')).toBeTruthy();
    act(() => FakeEventSource.last.emit('job_deleted', { id: 'j1' }));
    expect(await screen.findByText('kosong')).toBeTruthy();
    act(() => FakeEventSource.last.emit('resync', { skipped: 1 }));
    await waitFor(() => expect(apiState.listJobs).toHaveBeenCalledTimes(2));
    expect(screen.getByText('kosong')).toBeTruthy();
    act(() => FakeEventSource.last.emit('job', job));
    expect(screen.getByText('kosong')).toBeTruthy();
  });

  it('delete ganda 404 diperlakukan sudah hilang', async () => {
    vi.stubGlobal('EventSource', FakeEventSource);
    apiState.listJobs.mockResolvedValue([job]);
    apiState.deleteJob.mockRejectedValue(new ApiError('tidak ada', 404));
    render(<JobsProvider><Probe /></JobsProvider>);
    expect(await screen.findByText('j1')).toBeTruthy();
    act(() => screen.getByRole('button', { name: 'hapus' }).click());
    expect(await screen.findByText('kosong')).toBeTruthy();
    expect(apiState.deleteJob).toHaveBeenCalledWith('j1', 'succeeded');
  });
});
