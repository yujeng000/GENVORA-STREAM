-- v0.3: parameter job (JSON), mis. {"language":"en"} untuk transkripsi. Dipakai ulang saat retry.
ALTER TABLE jobs ADD COLUMN params TEXT;
