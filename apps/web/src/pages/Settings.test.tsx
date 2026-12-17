// @vitest-environment jsdom
import { cleanup, render, screen } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { Settings } from './Settings';

vi.mock('../hooks/useOptions', () => ({
  useOptions: () => ({
    options: { translation_enabled: true, subtitle_mode: 'both', target_language: 'id', source_language: 'auto' },
    effective: { translation_enabled: true, subtitle_mode: 'both', target_language: 'id', source_language: 'auto', playback_mode: 'subtitled' },
    loaded: true,
    error: null,
    update: vi.fn(),
    reset: vi.fn(),
  }),
}));

afterEach(cleanup);

describe('halaman Pengaturan', () => {
  it('saklar terjemahan dan lane audio asli/terjemahan ada, tanpa saklar atau lane dubbing', () => {
    const { container } = render(
      <MemoryRouter>
        <Settings />
      </MemoryRouter>,
    );
    expect(screen.getByRole('switch', { name: 'Terjemahan' })).toBeTruthy();
    expect(screen.getByText('Audio asli')).toBeTruthy();
    expect(screen.getByText('Mode putar:')).toBeTruthy();
    expect(screen.getByText('Subtitle terjemahan')).toBeTruthy();
    expect(screen.getByRole('heading', { name: 'Provider terjemahan' })).toBeTruthy();
    expect(screen.queryByRole('switch', { name: /dubbing/i })).toBeNull();
    expect(container.querySelector('.lane-dub')).toBeNull();
    expect(container.textContent).not.toMatch(/dubbing|TTS/i);
  });
});
