// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { AppHeader } from './AppHeader';
import { Orb } from './Orb';

vi.mock('../services/api', () => ({
  api: {
    listMedia: () =>
      Promise.resolve([
        {
          id: 'm1',
          display_name: 'Video Pembelajaran',
          size_bytes: 1024,
          created_at: 10,
          file_name: 'm1.mp4',
          info: { container: 'mp4', duration_secs: 90, bit_rate: null, video: { codec: 'h264', width: 1280, height: 720, fps: 30 }, audio: [] },
          browser_playable: true,
          playback_note: null,
          playback_file: null,
          source_url: null,
          transcript: null,
          overrides: null,
          translations: [],
        },
      ]),
  },
}));

afterEach(cleanup);

describe('pencarian header', () => {
  it('memuat judul media saat dibuka dan menautkan video serta halaman nyata', async () => {
    render(
      <MemoryRouter>
        <AppHeader live />
      </MemoryRouter>,
    );
    const input = screen.getByLabelText('Cari video atau halaman');
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: 'pembelajaran' } });
    const video = await screen.findByRole('link', { name: /Video Pembelajaran/ });
    expect(video.getAttribute('href')).toBe('/watch/m1');

    fireEvent.change(input, { target: { value: 'antrean' } });
    expect(screen.getByRole('link', { name: /Antrean/ }).getAttribute('href')).toBe('/queue');

    fireEvent.change(input, { target: { value: 'dubbing' } });
    expect(screen.getByText('Tidak ada video atau halaman yang cocok.')).toBeTruthy();
    expect(screen.getByText('Terhubung langsung')).toBeTruthy();
  });

  it('keadaan kosong dinyatakan dan Escape menutup hasil', async () => {
    render(
      <MemoryRouter>
        <AppHeader live={false} />
      </MemoryRouter>,
    );
    const input = screen.getByLabelText('Cari video atau halaman');
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: 'tidak-ada-yang-cocok' } });
    expect(await screen.findByText('Tidak ada video atau halaman yang cocok.')).toBeTruthy();
    fireEvent.keyDown(input, { key: 'Escape' });
    expect(screen.queryByText('Tidak ada video atau halaman yang cocok.')).toBeNull();
    expect(screen.getByText('Menyambung ulang…')).toBeTruthy();
  });
});

describe('orb dekoratif', () => {
  it('cincin persen hanya untuk job berjalan dan tidak menjadi progressbar ganda', () => {
    const { container, rerender } = render(<Orb phase="running" kind="transcribe" percent={67} />);
    expect(container.querySelector('.orb')?.getAttribute('data-phase')).toBe('running');
    expect(container.querySelector('.orb')?.getAttribute('aria-hidden')).toBe('true');
    expect(container.querySelector('.orb-ring-value')).toBeTruthy();
    expect(screen.queryByRole('progressbar')).toBeNull();

    rerender(<Orb phase="queued" kind="translate" percent={null} />);
    expect(container.querySelector('.orb-ring-value')).toBeNull();

    rerender(<Orb phase="running" kind="import_cloud" percent={10} live={false} />);
    expect(container.querySelector('.orb')?.getAttribute('data-live')).toBe('false');
  });
});
