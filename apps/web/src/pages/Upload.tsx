import { useState } from 'react';
import { Icon } from '../components/Icon';
import { TrimUpload } from '../components/TrimUpload';
import { UploadDropzone } from '../components/UploadDropzone';

export function Upload() {
  const [mode, setMode] = useState<'full' | 'trim'>('full');
  return (
    <>
      <h1>Unggah video</h1>
      <p className="lead">MP4, WebM, MKV, MOV, atau M4V. Pilih video utuh, atau potong bagian yang mau diproses saja.</p>
      <div className="upload-modes" role="group" aria-label="Mode unggah">
        <button type="button" className="btn" aria-pressed={mode === 'full'} data-active={mode === 'full'} onClick={() => setMode('full')}>
          <Icon name="film" /> Video utuh
        </button>
        <button type="button" className="btn" aria-pressed={mode === 'trim'} data-active={mode === 'trim'} onClick={() => setMode('trim')}>
          <Icon name="scissors" /> Potong bagian
        </button>
      </div>
      {mode === 'full' ? (
        <>
          <p className="muted">Upload dapat dilanjutkan bila terputus, dan file asli disimpan apa adanya.</p>
          <UploadDropzone />
        </>
      ) : (
        <TrimUpload />
      )}
    </>
  );
}
