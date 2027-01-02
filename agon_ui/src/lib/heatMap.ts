export interface LatLng {
  lat: number
  lng: number
}

/** A point on the pitch, each axis 0–1 across it. */
export interface PitchPoint {
  x: number
  y: number
}

const METRES_PER_DEG_LAT = 110_540
const METRES_PER_DEG_LNG = 111_320

/** The value `p` of the way through the sorted `values`. */
function percentile(sorted: number[], p: number): number {
  const i = (sorted.length - 1) * p
  const lo = Math.floor(i)
  const hi = Math.ceil(i)
  return sorted[lo] + (sorted[hi] - sorted[lo]) * (i - lo)
}

/**
 * Lays GPS fixes out on a pitch, with no knowledge of where the pitch is.
 *
 * The fixes are turned into metres from their centroid, then rotated so the
 * direction they spread furthest in runs along x (the pitch's length). The
 * 2nd–98th percentile of each axis then becomes the pitch edge, so a few
 * stray fixes don't shrink the map. Which end is which is not known, so the
 * map may come out mirrored.
 */
export function layOutOnPitch(fixes: LatLng[]): { points: PitchPoint[]; lengthM: number; widthM: number } | null {
  if (fixes.length < 2) return null
  const lat0 = fixes.reduce((s, f) => s + f.lat, 0) / fixes.length
  const lng0 = fixes.reduce((s, f) => s + f.lng, 0) / fixes.length
  const cosLat = Math.cos((lat0 * Math.PI) / 180)
  const metres = fixes.map((f) => ({
    x: (f.lng - lng0) * METRES_PER_DEG_LNG * cosLat,
    y: (f.lat - lat0) * METRES_PER_DEG_LAT,
  }))

  let sxx = 0
  let syy = 0
  let sxy = 0
  for (const m of metres) {
    sxx += m.x * m.x
    syy += m.y * m.y
    sxy += m.x * m.y
  }
  const angle = 0.5 * Math.atan2(2 * sxy, sxx - syy)
  const cos = Math.cos(-angle)
  const sin = Math.sin(-angle)
  const rotated = metres.map((m) => ({ x: m.x * cos - m.y * sin, y: m.x * sin + m.y * cos }))

  const xs = rotated.map((r) => r.x).sort((a, b) => a - b)
  const ys = rotated.map((r) => r.y).sort((a, b) => a - b)
  const minX = percentile(xs, 0.02)
  const maxX = percentile(xs, 0.98)
  const minY = percentile(ys, 0.02)
  const maxY = percentile(ys, 0.98)
  const lengthM = maxX - minX
  const widthM = maxY - minY
  if (lengthM < 1 || widthM < 1) return null

  const clamp = (v: number) => Math.min(1, Math.max(0, v))
  return {
    points: rotated.map((r) => ({ x: clamp((r.x - minX) / lengthM), y: clamp((r.y - minY) / widthM) })),
    lengthM,
    widthM,
  }
}
