// The values here will be replaced by set-runtime-env.sh in docker build
const runtimeEnv = {
  VITE_SUPABASE_URL: '${VITE_SUPABASE_URL}',
  VITE_SUPABASE_ANON_KEY: '${VITE_SUPABASE_ANON_KEY}',
  // When set, the web app signs in through Authorizer instead of Supabase.
  VITE_AUTHORIZER_URL: '${VITE_AUTHORIZER_URL}',
  VITE_AUTHORIZER_CLIENT_ID: '${VITE_AUTHORIZER_CLIENT_ID}',
  // Firebase Web SDK config for push notifications (see src/lib/firebase.ts).
  // All of these are the public, client-safe identifiers Firebase's own docs
  // ship straight into the bundle — nothing here is a secret. VAPID_KEY is the
  // *public* half of the Web Push key pair (Console → Project Settings →
  // Cloud Messaging → Web configuration), which currently has to be generated
  // by hand; until it's set, push registration stays disabled (see
  // isFirebaseConfigured in src/lib/firebase.ts).
  VITE_FIREBASE_API_KEY: '${VITE_FIREBASE_API_KEY}',
  VITE_FIREBASE_AUTH_DOMAIN: '${VITE_FIREBASE_AUTH_DOMAIN}',
  VITE_FIREBASE_PROJECT_ID: '${VITE_FIREBASE_PROJECT_ID}',
  VITE_FIREBASE_STORAGE_BUCKET: '${VITE_FIREBASE_STORAGE_BUCKET}',
  VITE_FIREBASE_MESSAGING_SENDER_ID: '${VITE_FIREBASE_MESSAGING_SENDER_ID}',
  VITE_FIREBASE_APP_ID: '${VITE_FIREBASE_APP_ID}',
  VITE_FIREBASE_VAPID_KEY: '${VITE_FIREBASE_VAPID_KEY}',
  // Google Maps JS API key, for Places Autocomplete on a match's location
  // field (see src/lib/googleMaps.ts). Public/client-safe, same as the
  // Firebase values above — restricted by HTTP referrer, not by secrecy.
  // Unset means the location field stays plain text, no autocomplete.
  VITE_GOOGLE_MAPS_API_KEY: '${VITE_GOOGLE_MAPS_API_KEY}',
  // PostHog project API key + API host (see src/lib/posthog.ts). Public/
  // client-safe, same as the Firebase/Maps values above — PostHog's project
  // key is meant to ship in the bundle, it's not a secret. Unset means
  // analytics stay off (isPosthogConfigured).
  VITE_POSTHOG_KEY: '${VITE_POSTHOG_KEY}',
  VITE_POSTHOG_HOST: '${VITE_POSTHOG_HOST}',
  // Pulumi stack name (e.g. "staging", "prod") — one PostHog project is
  // shared across environments, so every event is tagged with this as a
  // super property to tell them apart (see src/lib/posthog.ts).
  VITE_POSTHOG_ENVIRONMENT: '${VITE_POSTHOG_ENVIRONMENT}',
}

type RuntimeEnv = typeof runtimeEnv;

export function getRuntimeEnv(): RuntimeEnv {
  if (import.meta.env.DEV) {
    return {
      VITE_SUPABASE_URL: import.meta.env.VITE_SUPABASE_URL,
      VITE_SUPABASE_ANON_KEY: import.meta.env.VITE_SUPABASE_ANON_KEY,
      VITE_AUTHORIZER_URL: import.meta.env.VITE_AUTHORIZER_URL,
      VITE_AUTHORIZER_CLIENT_ID: import.meta.env.VITE_AUTHORIZER_CLIENT_ID,
      VITE_FIREBASE_API_KEY: import.meta.env.VITE_FIREBASE_API_KEY,
      VITE_FIREBASE_AUTH_DOMAIN: import.meta.env.VITE_FIREBASE_AUTH_DOMAIN,
      VITE_FIREBASE_PROJECT_ID: import.meta.env.VITE_FIREBASE_PROJECT_ID,
      VITE_FIREBASE_STORAGE_BUCKET: import.meta.env.VITE_FIREBASE_STORAGE_BUCKET,
      VITE_FIREBASE_MESSAGING_SENDER_ID: import.meta.env.VITE_FIREBASE_MESSAGING_SENDER_ID,
      VITE_FIREBASE_APP_ID: import.meta.env.VITE_FIREBASE_APP_ID,
      VITE_FIREBASE_VAPID_KEY: import.meta.env.VITE_FIREBASE_VAPID_KEY,
      VITE_GOOGLE_MAPS_API_KEY: import.meta.env.VITE_GOOGLE_MAPS_API_KEY,
      VITE_POSTHOG_KEY: import.meta.env.VITE_POSTHOG_KEY,
      VITE_POSTHOG_HOST: import.meta.env.VITE_POSTHOG_HOST,
      VITE_POSTHOG_ENVIRONMENT: import.meta.env.VITE_POSTHOG_ENVIRONMENT,
    };
  }

  return runtimeEnv;
}

