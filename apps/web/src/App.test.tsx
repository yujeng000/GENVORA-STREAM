// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { App } from './App';

vi.mock('./hooks/useAuth', () => ({
  useAuth: () => ({ authRequired: false, logout: () => Promise.resolve() }),
}));
vi.mock('./hooks/useJobs', () => ({
  useJobs: () => ({ jobs: [], active: 0, live: true, jobFor: () => undefined, cancel: () => Promise.resolve(), retry: () => Promise.resolve(), transcribe: () => Promise.resolve() }),
}));
vi.mock('./hooks/useSystemResources', () => ({
  useSystemResources: () => ({ resources: null, error: null }),
}));
vi.mock('./services/api', () => ({
  api: {
    health: () => Promise.reject(new Error('fixture')),
    listMedia: () => Promise.resolve([]),
    dashboardStats: () => Promise.reject(new Error('fixture')),
    modules: () => Promise.reject(new Error('fixture')),
    systemResources: () => Promise.reject(new Error('fixture')),
    thumbnailUrl: (id: string) => `/api/media/${id}/thumbnail`,
  },
}));

afterEach(() => {
  cleanup();
  window.localStorage.clear();
});

describe('sidebar command center', () => {
  it('collapsed tetap mempunyai nama aksesibel untuk semua menu Indonesia', () => {
    const { container } = render(
      <MemoryRouter>
        <App />
      </MemoryRouter>,
    );
    for (const label of ['Beranda', 'Streaming online', 'Unggah video', 'Pustaka', 'Subtitle', 'Antrean', 'Provider', 'Pengaturan']) {
      expect(screen.getByRole('link', { name: label })).toBeTruthy();
    }
    fireEvent.click(screen.getByRole('button', { name: 'Perkecil menu' }));
    expect(container.querySelector('.shell')?.getAttribute('data-collapsed')).toBe('true');
    for (const label of ['Beranda', 'Streaming online', 'Unggah video', 'Pustaka', 'Subtitle', 'Antrean', 'Provider', 'Pengaturan']) {
      expect(screen.getByRole('link', { name: label })).toBeTruthy();
    }
    expect(screen.getByRole('button', { name: 'Perluas menu' }).getAttribute('aria-expanded')).toBe('false');
    expect(window.localStorage.getItem('gv-rail-collapsed')).toBe('1');
    // Rev4: tanpa maskot; panel status sistem ringkas berlabel teks nyata.
    expect(container.querySelector('.nana-mascot')).toBeNull();
    expect(container.textContent?.toLowerCase()).not.toContain('nana');
    expect(container.querySelector('.rail-system')?.textContent).toContain('Status sistem');
  });
});
