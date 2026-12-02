/**
 * MAMBO website — Next.js static export for GitHub Pages.
 *
 * - `output: 'export'`  → fully static `out/` (Pages has no server runtime).
 * - `trailingSlash`     → every route exports as `<route>/index.html`, which is
 *                         how GitHub Pages resolves directory URLs.
 * - `images.unoptimized`→ the Next image optimizer needs a server; Pages has none.
 * - `basePath`/`assetPrefix` → set NEXT_PUBLIC_BASE_PATH (e.g. "/salsa") to host
 *                         on the project-pages subpath (https://<user>.github.io/<repo>/)
 *                         before the mambo.build custom domain is live. Leave unset
 *                         (default "") once the custom domain serves at the root.
 */
const basePath = process.env.NEXT_PUBLIC_BASE_PATH || '';

/** @type {import('next').NextConfig} */
const nextConfig = {
  output: 'export',
  trailingSlash: true,
  images: { unoptimized: true },
  basePath,
  assetPrefix: basePath || undefined,
};

export default nextConfig;
