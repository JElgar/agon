/**
 * Picking a right-sized copy of an uploaded image.
 *
 * The worker re-encodes every upload into metadata-free WebP variants at
 * `…/{purpose}/{id}/{size}.webp`, each fitted within size × size, and the API
 * hands out the largest (`/2048.webp`). Every size always exists, so swapping
 * the size segment is safe. Keep `VARIANT_SIZES` equal to the worker's list in
 * `agon_worker/src/image_variants.rs`.
 *
 * URLs that don't follow that shape are returned untouched: uploads from
 * before variants existed, and signed match-header URLs (their query string
 * signs the exact path, so the path can't change).
 */
const VARIANT_SIZES = [128, 256, 512, 1024, 2048] as const

const VARIANT_URL = /^(.*\/)(\d+)\.webp$/

/**
 * The smallest variant of `url` that still looks sharp when drawn
 * `cssPx` CSS pixels across on this screen.
 */
export function sizedImageUrl(url: string, cssPx: number): string
export function sizedImageUrl(url: string | undefined, cssPx: number): string | undefined
export function sizedImageUrl(url: string | undefined, cssPx: number): string | undefined {
  if (!url) return url
  const match = VARIANT_URL.exec(url)
  if (!match || !(VARIANT_SIZES as readonly number[]).includes(Number(match[2]))) return url
  const dpr = typeof window === 'undefined' ? 1 : window.devicePixelRatio || 1
  const needed = cssPx * dpr
  const size = VARIANT_SIZES.find((s) => s >= needed) ?? VARIANT_SIZES[VARIANT_SIZES.length - 1]
  return `${match[1]}${size}.webp`
}
