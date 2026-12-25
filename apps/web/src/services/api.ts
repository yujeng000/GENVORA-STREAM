import type {
  AuthState,
  CloudAssistedSession,
  CloudAuthStatus,
  CloudDeviceStart,
  CloudItem,
  CloudStatus,
  DashboardStats,
  Health,
  Job,
  JobPage,
  MediaRecord,
  ModuleLogs,
  ModuleStatus,
  ModulesResponse,
  ProcessingOptions,
  ProviderAttempt,
  ProvidersResponse,
  RelayRequest,
  RelaySession,
  ResolvedSource,
  SettingsResponse,
  SystemResources,
  SourceCheck,
  Transcript,
  Translation,
  TranslationStatus,
  TrimRequest,
  VideoOverrides,
  VideoSettingsResponse,
} from '../types';

export class ApiError extends Error {
  status: number;
  code?: string;
  module?: ModuleStatus | null;
  requiresConfirmation?: boolean;
  constructor(message: string, status: number, extra?: { code?: string; module?: ModuleStatus | null; requiresConfirmation?: boolean }) {
    super(message);
    this.status = status;
    this.code = extra?.code;
    this.module = extra?.module;
    this.requiresConfirmation = extra?.requiresConfirmation;
  }
}

export const UNAUTHORIZED_EVENT = 'gv:unauthorized';
const PUBLIC_PATHS = ['/auth/login', '/auth/me', '/auth/logout', '/health'];

export function notifyUnauthorized(): void {
  window.dispatchEvent(new Event(UNAUTHORIZED_EVENT));
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  let res: Response;
  try {
    res = await fetch(`/api${path}`, { credentials: 'same-origin', ...init });
  } catch {
    throw new ApiError('Backend tidak dapat dihubungi. Pastikan genvora-core sedang berjalan.', 0);
  }
  if (!res.ok) {
    if (res.status === 401 && !PUBLIC_PATHS.includes(path)) notifyUnauthorized();
    let msg = `Permintaan gagal (${res.status})`;
    let extra: { code?: string; module?: ModuleStatus | null; requiresConfirmation?: boolean } | undefined;
    try {
      const body = await res.json();
      msg = body?.error?.message ?? msg;
      extra = { code: body?.error?.code, module: body?.module, requiresConfirmation: body?.requires_confirmation };
    } catch {
      /* body bukan JSON */
    }
    throw new ApiError(msg, res.status, extra);
  }
  return res.status === 204 ? (undefined as T) : ((await res.json()) as T);
}

const json = (method: string, body?: unknown): RequestInit => ({
  method,
  headers: { 'Content-Type': 'application/json' },
  body: body === undefined ? undefined : JSON.stringify(body),
});
const enc = encodeURIComponent;

export const api = {
  health: () => request<Health>('/health'),
  systemResources: () => request<SystemResources>('/system/resources'),
  dashboardStats: () => request<DashboardStats>('/dashboard/stats?days=30'),
  /** URL thumbnail frame asli; <img> membawa cookie sesi same-origin. */
  thumbnailUrl: (id: string) => `/api/media/${enc(id)}/thumbnail`,
  me: () => request<AuthState>('/auth/me'),
  login: (password: string) => request<AuthState>('/auth/login', json('POST', { password })),
  logout: () => request<void>('/auth/logout', json('POST')),
  getSettings: () => request<SettingsResponse>('/settings'),
  putSettings: (o: ProcessingOptions) => request<SettingsResponse>('/settings', json('PUT', o)),
  validateSource: (url: string) => request<SourceCheck>('/sources/validate', json('POST', { url })),
  resolveSource: (url: string) => request<ResolvedSource>('/sources/resolve', json('POST', { url })),
  createRelay: (body: RelayRequest) => request<RelaySession>('/relay', json('POST', body)),
  listMedia: () => request<{ items: MediaRecord[] }>('/media').then((r) => r.items),
  getMedia: (id: string) => request<MediaRecord>(`/media/${enc(id)}`),
  deleteMedia: (id: string) => request<void>(`/media/${enc(id)}`, { method: 'DELETE' }),
  prepareMedia: (id: string) => request<Job>(`/media/${enc(id)}/prepare`, json('POST')),
  trimMedia: (id: string, body: TrimRequest) => request<Job>(`/media/${enc(id)}/trim`, json('POST', body)),
  transcribe: (id: string, language: string | null) => request<Job>(`/media/${enc(id)}/transcribe`, json('POST', { language })),
  getTranscript: (id: string) => request<Transcript>(`/media/${enc(id)}/transcript`),
  deleteTranscript: (id: string) => request<void>(`/media/${enc(id)}/transcript`, { method: 'DELETE' }),
  transcriptUrl: (id: string, ext: 'vtt' | 'srt') => `/api/media/${enc(id)}/transcript.${ext}`,
  importSource: (url: string, confirmRights: boolean) => request<Job>('/sources/import', json('POST', { url, confirm_rights: confirmRights })),
  /** Modul cloud generik (v0.10). Tanpa kredensial/token; kode ekstraksi hanya diteruskan sekali. */
  cloudStatus: () => request<CloudStatus>('/cloud'),
  cloudAuthStart: () => request<CloudDeviceStart>('/cloud/auth/start', json('POST', {})),
  cloudAuthPoll: () => request<CloudAuthStatus>('/cloud/auth/poll', json('POST', {})),
  cloudLogout: () => request<CloudAuthStatus>('/cloud/logout', json('POST', {})),
  cloudResolve: (url: string, extractionCode: string) =>
    request<CloudItem>('/cloud/resolve', json('POST', { url, extraction_code: extractionCode || null })),
  cloudImport: (itemId: string, confirmRights: boolean) =>
    request<Job>('/cloud/import', json('POST', { item_id: itemId, confirm_rights: confirmRights })),
  /** Unduh terbantu (GenVora-Cloud v1.0.0): pengguna login dan mengunduh sendiri di situs resmi; tidak ada kata sandi/cookie di sini. */
  cloudAssistedStart: (url: string, confirmRights: boolean) =>
    request<CloudAssistedSession>('/cloud/assisted/sessions', json('POST', { url, confirm_rights: confirmRights })),
  cloudAssistedSession: (id: string) => request<CloudAssistedSession>(`/cloud/assisted/sessions/${enc(id)}`),
  cloudAssistedCancel: (id: string) => request<CloudAssistedSession>(`/cloud/assisted/sessions/${enc(id)}/cancel`, json('POST', {})),
  cloudAssistedImport: (id: string, candidateId: string, confirmRights: boolean, targetLanguage: string, autoProcess: boolean) =>
    request<Job>(`/cloud/assisted/sessions/${enc(id)}/import`, json('POST', { candidate_id: candidateId, confirm_rights: confirmRights, target_language: targetLanguage, auto_process: autoProcess })),
  getVideoSettings: (id: string) => request<VideoSettingsResponse>(`/media/${enc(id)}/settings`),
  putVideoSettings: (id: string, o: VideoOverrides) => request<VideoSettingsResponse>(`/media/${enc(id)}/settings`, json('PUT', o)),
  translationStatus: () => request<TranslationStatus>('/translation'),
  translate: (id: string) => request<Job>(`/media/${enc(id)}/translate`, json('POST')),
  getTranslation: (id: string, lang: string) => request<Translation>(`/media/${enc(id)}/translation?lang=${enc(lang)}`),
  deleteTranslation: (id: string, lang: string) => request<void>(`/media/${enc(id)}/translation?lang=${enc(lang)}`, { method: 'DELETE' }),
  /** Subtitle ganda. `v` hanya untuk membuang cache browser saat hasil berubah. */
  subtitleUrl: (id: string, ext: 'vtt' | 'srt', mode: 'original' | 'translated' | 'both', lang: string, v?: number) =>
    `/api/media/${enc(id)}/subtitle.${ext}?mode=${mode}&lang=${enc(lang)}${v === undefined ? '' : `&v=${v}`}`,
  /** Pemantauan rantai provider terjemahan (v0.6). Tanpa URL, API key, biaya, atau kuota. */
  providers: () => request<ProvidersResponse>('/providers'),
  /** Riwayat percobaan provider terjemahan terbaru. */
  providerHistory: (limit = 50) => request<{ items: ProviderAttempt[]; limit: number }>(`/providers/history?limit=${limit}`).then((r) => r.items),
  /** Modul & mesin (v0.13.0): browser hanya mengirim id enum + aksi/konfirmasi. */
  modules: () => request<ModulesResponse>('/modules'),
  moduleStart: (id: ModuleStatus['id']) => request<ModuleStatus>(`/modules/${enc(id)}/start`, json('POST', {})),
  moduleStop: (id: ModuleStatus['id'], confirmActive = false) =>
    request<ModuleStatus>(`/modules/${enc(id)}/stop`, json('POST', { confirm_active: confirmActive })),
  moduleRestart: (id: ModuleStatus['id'], confirmActive = false) =>
    request<ModuleStatus>(`/modules/${enc(id)}/restart`, json('POST', { confirm_active: confirmActive })),
  modulesStartAll: () => request<ModulesResponse>('/modules/start-all', json('POST', {})),
  moduleLogs: (id: ModuleStatus['id'], limit = 50) => request<ModuleLogs>(`/modules/${enc(id)}/logs?limit=${limit}`),
  listJobs: () => request<JobPage>('/jobs').then((r) => r.items),
  /** Satu halaman riwayat job; query-nya dibuat `jobPageQuery` di lib/jobs. */
  listJobPage: (query: string) => request<JobPage>(`/jobs?${query}`),
  cancelJob: (id: string) => request<Job>(`/jobs/${enc(id)}/cancel`, json('POST')),
  retryJob: (id: string) => request<Job>(`/jobs/${enc(id)}/retry`, json('POST')),
  deleteJob: (id: string, expectedStatus?: string) =>
    request<void>(`/jobs/${enc(id)}${expectedStatus ? `?expected_status=${enc(expectedStatus)}` : ''}`, { method: 'DELETE' }),
  streamUrl: (id: string) => `/api/media/${enc(id)}/stream`,
};
