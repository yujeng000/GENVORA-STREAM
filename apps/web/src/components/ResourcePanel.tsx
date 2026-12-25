import { resourceMetrics } from '../lib/resources';
import type { SystemResources } from '../types';
import { Icon } from './Icon';

/**
 * Panel monitoring resource asli (v0.14.0): CPU/RAM/GPU/disk/jaringan dari
 * backend. Nilai yang tidak terbaca tampil "tidak tersedia" tanpa bar —
 * tidak ada angka contoh dari gambar referensi.
 */
export function ResourcePanel({ resources, error }: { resources: SystemResources | null; error?: string | null }) {
  return (
    <section className="glass-panel resource-panel" aria-label="Monitoring resource">
      <div className="panel-head">
        <h2>
          <Icon name="server" className="panel-title-icon" />
          Monitoring Resource
        </h2>
        <span className="muted resource-note">{resources ? 'data asli mesin ini' : 'memuat…'}</span>
      </div>
      {error && !resources ? (
        <p className="alert" role="alert">
          Monitoring tidak dapat dimuat: {error}
        </p>
      ) : !resources ? (
        <p className="muted">Memuat monitoring…</p>
      ) : (
        <>
          <ul className="resource-grid">
            {resourceMetrics(resources).map((metric) => (
              <li key={metric.id} data-metric={metric.id}>
                <span className="resource-label">{metric.label}</span>
                <strong className="resource-value">{metric.value}</strong>
                {metric.bar !== null ? (
                  <span
                    className="bar resource-bar"
                    role="progressbar"
                    aria-label={`${metric.label} ${metric.value}`}
                    aria-valuenow={Math.round(metric.bar)}
                    aria-valuemin={0}
                    aria-valuemax={100}
                  >
                    <i style={{ width: `${metric.bar}%` }} />
                  </span>
                ) : (
                  <span className="resource-bar-empty" aria-hidden="true" />
                )}
                <small className="muted">{metric.detail}</small>
              </li>
            ))}
          </ul>
          {error && (
            <p className="muted" role="status">
              Sampel terakhir ditampilkan; pembaruan gagal: {error}
            </p>
          )}
        </>
      )}
    </section>
  );
}
