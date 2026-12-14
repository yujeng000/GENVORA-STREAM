import { UploadDropzone } from '../components/UploadDropzone';

export function Upload() {
  return (
    <>
      <h1>Unggah video</h1>
      <p className="lead">MP4, WebM, MKV, MOV, atau M4V. Upload dapat dilanjutkan bila terputus, dan file asli disimpan apa adanya.</p>
      <UploadDropzone />
    </>
  );
}
