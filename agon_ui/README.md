# Agon UI

A modern React 19 application with Tailwind CSS, shadcn/ui, PWA support, and Supabase authentication.

## Features

- ⚛️ React 19 with TypeScript
- 🎨 Tailwind CSS for styling
- 📱 PWA support (installable app)
- 🔐 Supabase authentication with Google OAuth
- 🧩 shadcn/ui component library
- 🔌 Typed API hooks backed by the shared Rust client
- ⚡ Vite for fast development

## Setup

1. Clone and install dependencies:
```bash
cd agon_ui
npm install
```

2. Configure environment variables:
```bash
cp .env.example .env
```

Edit `.env` and add your configuration:
```
VITE_SUPABASE_URL=your_supabase_project_url
VITE_SUPABASE_ANON_KEY=your_supabase_anon_key
```

3. Generate the API types and build the shared Rust bindings. From the repository root, run

```bash
rustup target add wasm32-unknown-unknown
cargo install --locked wasm-bindgen-cli --version 0.2.100
make generate
cd agon_ui
npm run build:wasm
```

4. Start the development server
```bash
npm run dev
```

## PWA Installation

When deployed, users can install the app on their devices:
- **Desktop**: Click the install button in the browser address bar
- **Mobile**: Use "Add to Home Screen" option in the browser menu

## Development Commands

- `npm run dev` - Start development server
- `npm run build` - Build for production
- `npm run preview` - Preview production build
- `npm run lint` - Run ESLint

## Project Structure

```
src/
├── api/               # Typed API hooks backed by the shared Rust client
├── components/
│   ├── auth/          # Authentication components
│   └── ui/            # shadcn/ui components
├── hooks/             # Custom React hooks
│   ├── useAuth.tsx    # Authentication state management
│   └── useApi.ts      # API client hooks
├── lib/               # Utility functions and configurations
│   ├── api-client.ts  # Typed query adapter for the Rust client
│   ├── supabase.ts    # Supabase client
│   └── utils.ts       # General utilities
└── App.tsx            # Main application component
```

## Authentication

The app uses Supabase for authentication with the following features:
- **Google OAuth**: One-click sign in with Google
- **Email/password**: Traditional authentication method
- **Automatic session management**: JWT tokens handled automatically
- **Protected routes**: All API calls authenticated with user tokens
- **Sign out functionality**: Clean session termination

## API Client

Import `$api` or `fetchClient` from `@/lib/api-client`. The adapter preserves
OpenAPI TypeScript inference and TanStack Query keys. It resolves the active
session and delegates to WASM. Use `live` for paginated scoring and conflict
recovery. Regenerate the types with `make generate` at the repository root
when the service contract changes. Rebuild WASM whenever Rust changes.

Run `node scripts/test-api-wasm.mjs` after `npm run build:wasm` to exercise
the release bindings against the local service schema and mocked responses.

## Testing

Full browser end-to-end tests live in `e2e/` (Playwright) — see
`e2e/README.md` for what they cover and how to run them. They're separate
from `agon_tests` at the repo root, which tests the API directly and doesn't
touch the browser.

## Adding shadcn/ui Components

To add more shadcn/ui components:

```bash
npx shadcn@latest add [component-name]
```

Note: React 19 may require `--force` flag for some installations due to peer dependency issues.
