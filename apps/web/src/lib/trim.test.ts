import { describe, expect, it } from 'vitest';
import { clipLabel, formatClockMs, parseClockInput, validateTrimRange } from './trim';
import type { MediaRecord } from '../types';

describe('potong video', () => {
  it('memformat dan membaca waktu mm:ss / jj:mm:ss', () => {
    expect(formatClockMs(600_000)).toBe('10:00');
    expect(formatClockMs(3_900_000)).toBe('1:05:00');
    expect(parseClockInput('10:00')).toBe(600_000);
    expect(parseClockInput('1:05:00')).toBe(3_900_000);
    expect(parseClockInput('10:60')).toBeNull();
    expect(parseClockInput('abc')).toBeNull();
    expect(parseClockInput('1:60:00')).toBeNull();
  });

  it('memvalidasi rentang', () => {
    expect(validateTrimRange(0, 1000, 10_000)).toBeNull();
    expect(validateTrimRange(9000, 10_500, 10_000)).toBeNull();
    expect(validateTrimRange(-1, 2000, 10_000)).toMatch(/mulai/);
    expect(validateTrimRange(2000, 2000, 10_000)).toMatch(/sesudah/);
    expect(validateTrimRange(0, 999, 10_000)).toMatch(/minimal/);
    expect(validateTrimRange(0, 12_000, 10_000)).toMatch(/melewati/);
    expect(validateTrimRange(0, 2000, null)).toBeNull();
  });

  it('label potongan dari metadata', () => {
    const rec = { clip: { start_ms: 600_000, end_ms: 1_500_000 } } as MediaRecord;
    expect(clipLabel(rec)).toBe('Potongan 10:00–25:00');
    expect(clipLabel({ clip: null } as MediaRecord)).toBeNull();
  });
});
