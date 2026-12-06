/**
 * Sends a recording to a YouTube resumable-upload URL (see
 * `POST /matches/{id}/video/upload-session`) in pieces, so a dropped
 * connection costs one piece rather than the whole video.
 */

/** Google requires every piece but the last to be a multiple of 256 KiB. */
const CHUNK_BYTES = 16 * 256 * 1024
const MAX_ATTEMPTS = 6

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

export class UploadError extends Error {}

/**
 * Uploads `file` and resolves with the new YouTube video id. A piece that
 * fails is retried with a growing pause (Google ignores a piece it already
 * has); after `MAX_ATTEMPTS` the upload fails.
 */
export async function uploadToYoutube(
  uploadUrl: string,
  file: Blob,
  onProgress: (sentBytes: number, totalBytes: number) => void,
  signal?: AbortSignal,
): Promise<string> {
  const total = file.size
  let offset = 0

  while (offset < total) {
    const end = Math.min(offset + CHUNK_BYTES, total)
    let response: Response | null = null

    for (let attempt = 1; attempt <= MAX_ATTEMPTS; attempt++) {
      try {
        response = await fetch(uploadUrl, {
          method: 'PUT',
          headers: { 'Content-Range': `bytes ${offset}-${end - 1}/${total}` },
          body: file.slice(offset, end),
          signal,
        })
        // 308 means "send the next piece"; 200/201 means the video is complete.
        if (response.status === 308 || response.ok) break
        if (response.status < 500 && response.status !== 429) {
          throw new UploadError(`YouTube refused the upload (${response.status}).`)
        }
      } catch (e) {
        if (signal?.aborted || e instanceof UploadError) throw e
      }
      response = null
      if (attempt === MAX_ATTEMPTS) throw new UploadError('The upload kept failing. Check your connection and try again.')
      await sleep(Math.min(2000 * 2 ** attempt, 30_000))
    }

    offset = end
    onProgress(offset, total)
    if (response?.ok) {
      const body = (await response.json().catch(() => null)) as { id?: string } | null
      if (!body?.id) throw new UploadError("The upload finished but YouTube didn't return a video id.")
      return body.id
    }
  }
  throw new UploadError('The upload ended before YouTube confirmed it.')
}
