import createFetchClient from "openapi-fetch";
import createClient from "openapi-react-query";
import type { paths } from "@/types/api";
import { auth } from "./auth";

const REQUEST_TIMEOUT_MS = 30_000;

/** The server (or the gateway in front of it) didn't give a usable answer. Thrown so
 *  the query client retries it. */
export class TransientApiError extends Error {}

const fetchClient = createFetchClient<paths>({
  baseUrl: '/api',
  // A request that never answers would otherwise leave its screen loading forever.
  fetch: (request) =>
    fetch(
      new Request(request, {
        signal: AbortSignal.any([request.signal, AbortSignal.timeout(REQUEST_TIMEOUT_MS)]),
      }),
    ),
});

let signingOut: Promise<void> | null = null;

// Configure authentication middleware
fetchClient.use({
  async onRequest({ request }) {
    const session = await auth.getSession();
    const token = session?.access_token;
    
    if (token) {
      request.headers.set('Authorization', `Bearer ${token}`);
    }
    
    return request;
  },
  async onResponse({ request, response }) {
    // The API refused a token we sent: the session is no longer valid.
    if (response.status === 401 && request.headers.has('Authorization')) {
      signingOut ??= auth.signOut().finally(() => {
        signingOut = null;
      });
    }
    // Bad gateway, gateway timeout and rate limiting on a read are worth retrying.
    if (request.method === 'GET' && [429, 502, 504].includes(response.status)) {
      throw new TransientApiError(`Request failed (${response.status})`);
    }
    return response;
  },
});

export const $api = createClient(fetchClient);
export { fetchClient };
