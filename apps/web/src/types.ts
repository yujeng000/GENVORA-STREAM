// Tipe diturunkan dari kontrak: shared/contracts/openapi.yaml (jalankan `npm run gen:api` setelah mengubahnya).
import type { components } from './api-types.gen';

type S = components['schemas'];
export type SubtitleMode = S['SubtitleMode'];
export type PlaybackMode = S['PlaybackMode'];
export type SourceKind = S['SourceKind'];
export type ProcessingOptions = S['ProcessingOptions'];
export type EffectiveOptions = S['EffectiveOptions'];
export type SettingsResponse = S['SettingsResponse'];
export type Health = S['Health'];
export type AuthState = S['AuthState'];
export type SourceCheck = S['SourceCheck'];
export type ResolvedSource = S['ResolvedSource'];
export type RelayRequest = S['RelayRequest'];
export type RelaySession = S['RelaySession'];
export type MediaInfo = S['MediaInfo'];
export type MediaRecord = S['MediaRecord'];
export type Job = S['Job'];
export type JobKind = S['JobKind'];
export type Transcript = S['Transcript'];
export type TranscriptInfo = S['TranscriptInfo'];
export type Segment = S['Segment'];
export type TranscriptionStatus = S['TranscriptionStatus'];
export type JobStatus = S['JobStatus'];
export type VideoOverrides = S['VideoOverrides'];
export type VideoSettingsResponse = S['VideoSettingsResponse'];
export type Translation = S['Translation'];
export type TranslatedSegment = S['TranslatedSegment'];
export type TranslationInfo = S['TranslationInfo'];
export type TranslationStatus = S['TranslationStatus'];
export type TranslationProviderInfo = S['TranslationProviderInfo'];
export type ProviderKind = S['ProviderKind'];
export type ProviderRef = S['ProviderRef'];
export type TranslationProviderStatus = S['TranslationProviderStatus'];
export type ProvidersResponse = S['ProvidersResponse'];
export type ProviderAttempt = S['ProviderAttempt'];
export type JobPage = S['JobPage'];
export type JobCounts = S['JobCounts'];
export type CloudStatus = S['CloudStatus'];
export type CloudAuthStatus = S['CloudAuthStatus'];
export type CloudDeviceStart = S['CloudDeviceStart'];
export type CloudItem = S['CloudItem'];
export type CloudAssistedCandidate = S['CloudAssistedCandidate'];
export type CloudAssistedSession = S['CloudAssistedSession'];

/** Dapat diputar browser: file asli kompatibel, atau salinan hasil konversi sudah siap. */
export const isPlayable = (m: MediaRecord): boolean => m.browser_playable || m.playback_file !== null;
export const isActiveJob = (j: Job): boolean => j.status === 'queued' || j.status === 'running';
